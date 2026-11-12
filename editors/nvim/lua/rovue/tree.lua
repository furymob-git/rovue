local M = {}

local cli = require("rovue.cli")
local util = require("rovue.util")

M.orders = {}
M.case_insensitive = util.case_insensitive

local all_cache = {}
local all_loading = {}
local orders_loading = false
local orders_waiting = {}

local function same_path(left, right)
	left = util.normalize(left)
	right = util.normalize(right)
	if left == nil or right == nil then
		return false
	end
	if M.case_insensitive then
		return left:lower() == right:lower()
	end
	return left == right
end

local function is_inside(path, directory)
	path = util.normalize(path)
	directory = util.normalize(directory)
	if path == nil or directory == nil then
		return false
	end
	local prefix = directory
	if prefix:sub(-1) ~= "/" then
		prefix = prefix .. "/"
	end
	if M.case_insensitive then
		return path:lower():sub(1, #prefix) == prefix:lower()
	end
	return path:sub(1, #prefix) == prefix
end

local function new_node(data)
	return {
		path = util.normalize(data.path),
		rel = data.rel or "",
		name = data.name or util.basename(data.path),
		display = data.display or data.name or util.basename(data.path),
		class = data.class or "Folder",
		has_init = data.has_init or false,
		has_meta = data.has_meta or false,
		children = data.children,
		expanded = data.expanded or false,
		parent = data.parent,
		kind = data.kind or "instance",
		project = data.project,
		hidden = data.hidden or false,
		loading = nil,
	}
end

function M.sort(nodes, orders)
	orders = orders or M.orders or {}
	table.sort(nodes, function(left, right)
		local left_order = orders[left.class] or math.huge
		local right_order = orders[right.class] or math.huge
		if left_order ~= right_order then
			return left_order < right_order
		end
		local left_name = (left.display or ""):lower()
		local right_name = (right.display or ""):lower()
		if left_name ~= right_name then
			return left_name < right_name
		end
		return (left.name or "") < (right.name or "")
	end)
	return nodes
end

--- Reapply Studio's ExplorerOrder after `info --explorer-orders` arrives.
function M.resort(node, orders)
	if node == nil or node.children == nil then
		return
	end
	M.sort(node.children, orders)
	for _, child in ipairs(node.children) do
		M.resort(child, orders)
	end
end

function M.load_orders(cb, cwd)
	cb = cb or function() end
	if next(M.orders) ~= nil then
		cb(M.orders)
		return
	end
	if orders_loading then
		table.insert(orders_waiting, cb)
		return
	end
	orders_loading = true
	cli.run({ "info", "--explorer-orders" }, { cwd = cwd, timeout = 8000 }, function(ok, value)
		orders_loading = false
		if ok and type(value) == "table" and type(value.explorerOrders) == "table" then
			M.orders = value.explorerOrders
		end
		for _, fn in ipairs(orders_waiting) do
			fn(M.orders)
		end
		orders_waiting = {}
		cb(M.orders)
	end)
end

--- The lazy tree shown while browsing. Roots are collapsed unless the project
--- has exactly one root, which is expanded for convenience.
function M.project_node(project)
	local roots = {}
	for _, rule in ipairs(project.roots or {}) do
		local path = util.absolute(rule.path or rule.src or project.root or "src", project.dir)
		local has_meta = rule.hasMeta or false
		table.insert(
			roots,
			new_node({
				path = path,
				rel = util.relative(path, project.dir),
				name = rule.storageName or rule.name or util.basename(path),
				display = rule.displayName or rule.name or util.basename(path),
				class = rule.className or "Folder",
				has_init = rule.hasInitScript or false,
				has_meta = has_meta,
				kind = "root",
				-- A sync root without meta.yaml is a technical container. Its
				-- children are promoted under the project, like VS Code does.
				hidden = not has_meta,
				expanded = (not has_meta) or #project.roots == 1,
				project = project,
			})
		)
	end

	local node = new_node({
		path = project.dir,
		rel = "",
		name = project.name,
		display = project.name,
		class = "",
		children = roots,
		expanded = true,
		kind = "project",
		project = project,
	})
	for _, root in ipairs(roots) do
		root.parent = node
	end
	return node
end

--- A workspace containing several projects. The node itself is hidden so the
--- project folder headers are promoted to the top level, matching VS Code's
--- multi-root explorer. Lazy children keep the first render cheap.
function M.workspace_node(projects, dir)
	local root = util.normalize(dir)
	if root == nil or root == "" then
		root = projects[1] and projects[1].dir or vim.fn.getcwd()
	end
	local node = new_node({
		path = root,
		rel = "",
		name = util.basename(root),
		display = util.basename(root),
		class = "",
		children = {},
		expanded = true,
		kind = "workspace",
		hidden = true,
	})
	for _, project in ipairs(projects or {}) do
		local child = M.project_node(project)
		child.parent = node
		child.rel = util.relative(child.path, root)
		table.insert(node.children, child)
	end
	return node
end

--- Load one directory through `rovue ls --json`.
function M.load(node, cb)
	cb = cb or function() end
	if node == nil then
		cb()
		return
	end
	if node.kind == "project" then
		cb()
		return
	end
	if node.children ~= nil then
		cb()
		return
	end
	if node.loading then
		table.insert(node.loading, cb)
		return
	end
	node.loading = { cb }

	cli.run(
		{ "ls", node.path },
		{ cwd = node.project and node.project.dir or nil, timeout = 10000 },
		function(ok, value)
			local callbacks = node.loading or {}
			node.loading = nil

			if not ok or type(value) ~= "table" then
				node.children = {}
				node.error = type(value) == "table" and value.message or "Could not list this folder."
				for _, fn in ipairs(callbacks) do
					fn()
				end
				return
			end

			local children = {}
			for _, item in ipairs(value) do
				if item.IsDir then
					-- `ls` prints paths the way it received them. Both editors
					-- always pass an absolute directory, so this is absolute in
					-- practice; the project dir is the correct fallback.
					local path = util.absolute(item.Path, node.project and node.project.dir or node.path)
					table.insert(
						children,
						new_node({
							path = path,
							rel = util.relative(path, node.project.dir),
							name = item.Name,
							display = item.DisplayName or item.Name,
							class = item.ClassName or "Folder",
							has_init = item.HasInitScript or false,
							has_meta = item.HasMeta or false,
							parent = node,
							project = node.project,
						})
					)
				end
			end
			M.sort(children)
			node.children = children
			node.expanded = true
			for _, fn in ipairs(callbacks) do
				fn()
			end
		end
	)
end

local function from_json(data, parent, project, base, kind)
	-- The CLI emits absolute paths when it is given an absolute root. When a
	-- caller used a relative root, the path is relative to the project dir.
	-- Older CLIs omit `Path`; reconstruct it from the parent and storage name.
	local raw_path = data.Path
	if raw_path == nil then
		local name = data.StorageName or data.Name
		raw_path = parent and name and util.join(parent.path, name) or base
	end
	local path = util.absolute(raw_path, project.dir or base)
	local node = new_node({
		path = path,
		rel = util.relative(path, project.dir),
		name = data.StorageName or data.Name,
		display = data.DisplayName or data.Name,
		class = data.ClassName or "Folder",
		has_init = data.HasInitScript or false,
		has_meta = data.HasMeta or false,
		parent = parent,
		project = project,
		kind = kind or "instance",
		children = {},
	})
	if type(data.Children) == "table" then
		for _, child in ipairs(data.Children) do
			table.insert(node.children, from_json(child, node, project, path, "instance"))
		end
		M.sort(node.children)
	end
	return node
end

local function flatten(node, output)
	table.insert(output, node)
	if node.children then
		for _, child in ipairs(node.children) do
			flatten(child, output)
		end
	end
end

local function load_all_uncached(project, cb)
	local project_node = new_node({
		path = project.dir,
		rel = "",
		name = project.name,
		display = project.name,
		class = "",
		children = {},
		expanded = true,
		kind = "project",
		project = project,
	})

	local pending = #project.roots
	if pending == 0 then
		cb(project_node, {})
		return
	end

	for _, rule in ipairs(project.roots) do
		local root_path = util.absolute(rule.path or rule.src or project.root or "src", project.dir)
		cli.run({ "tree", root_path }, { cwd = project.dir, timeout = 20000 }, function(ok, value)
			if ok and type(value) == "table" then
				local root = from_json(value, project_node, project, root_path, "root")
				root.kind = "root"
				root.display = rule.displayName or root.display
				root.class = rule.className or root.class
				root.has_init = rule.hasInitScript or root.has_init
				root.has_meta = rule.hasMeta or root.has_meta
				root.hidden = not root.has_meta
				root.expanded = false
				table.insert(project_node.children, root)
			else
				local root = new_node({
					path = root_path,
					rel = util.relative(root_path, project.dir),
					name = rule.storageName or rule.name or util.basename(root_path),
					display = rule.displayName or rule.name or util.basename(root_path),
					class = rule.className or "Folder",
					has_init = rule.hasInitScript or false,
					has_meta = rule.hasMeta or false,
					parent = project_node,
					project = project,
					kind = "root",
					children = {},
					expanded = false,
					hidden = not (rule.hasMeta or false),
				})
				root.error = type(value) == "table" and value.message or nil
				table.insert(project_node.children, root)
			end

			pending = pending - 1
			if pending == 0 then
				-- Keep sync-rule order at the root level; each root's children
				-- are already sorted by Studio's ExplorerOrder.
				local all = {}
				flatten(project_node, all)
				all_cache[project.dir] = { project_node = project_node, all = all }
				cb(project_node, all)
			end
		end)
	end
end

--- Load the complete hierarchy in one call per sync root. Used by the picker,
--- sibling jumps and reveal. The lazy tree stays the default for browsing.
function M.load_all(project, cb)
	cb = cb or function() end
	local cached = all_cache[project.dir]
	if cached then
		cb(cached.project_node, cached.all)
		return
	end
	if all_loading[project.dir] then
		table.insert(all_loading[project.dir], cb)
		return
	end
	all_loading[project.dir] = { cb }
	load_all_uncached(project, function(project_node, all)
		local callbacks = all_loading[project.dir] or {}
		all_loading[project.dir] = nil
		for _, fn in ipairs(callbacks) do
			fn(project_node, all)
		end
	end)
end

function M.all(project, cb)
	M.load_all(project, cb)
end

function M.invalidate(project)
	if project == nil then
		return
	end
	all_cache[project.dir] = nil
end

function M.invalidate_all()
	all_cache = {}
end

function M.flatten(node, output)
	output = output or {}
	flatten(node, output)
	return output
end

function M.is_inside(path, directory)
	return is_inside(path, directory)
end

function M.find_by_path(root, path)
	if root == nil then
		return nil
	end
	if same_path(root.path, path) then
		return root
	end
	for _, child in ipairs(root.children or {}) do
		local found = M.find_by_path(child, path)
		if found then
			return found
		end
	end
	return nil
end

--- Deepest instance directory containing `path`. A buffer in
--- `Foo/Bar/init.luau` belongs to `Bar`, not `Foo`.
function M.instance_for_path(root, path)
	local best = nil
	local function walk(node)
		if (node.has_meta or node.has_init) and is_inside(path, node.path) then
			if best == nil or #node.path > #best.path then
				best = node
			end
		end
		for _, child in ipairs(node.children or {}) do
			walk(child)
		end
	end
	if root then
		walk(root)
	end
	return best
end

function M.expand_ancestors(node)
	local parent = node and node.parent
	while parent do
		parent.expanded = true
		parent = parent.parent
	end
end

function M.instances(all)
	local result = {}
	for _, node in ipairs(all or {}) do
		if node.kind ~= "project" and (node.has_meta or node.has_init) then
			table.insert(result, node)
		end
	end
	return result
end

return M
