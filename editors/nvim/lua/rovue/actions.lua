local M = {}

local cli = require("rovue.cli")
local project = require("rovue.project")
local tree = require("rovue.tree")
local util = require("rovue.util")

local class_cache = {}
local clipboard = nil

local function explorer()
	return require("rovue.explorer")
end

local function current()
	return explorer().current()
end

local function current_project()
	return explorer().project()
end

local function notify_error(value)
	local message = type(value) == "table" and value.message or tostring(value)
	util.notify(message or "Rovue command failed.", vim.log.levels.ERROR)
end

local function refresh(path)
	local view = explorer()
	view.refresh()
	if path then
		view.reveal(path)
	end
end

local function is_script(node)
	local class = node.class
	return class == "Script" or class == "LocalScript" or class == "ModuleScript" or node.has_init
end

local function is_container(node)
	return node.kind == "root"
		or (node.has_meta and not is_script(node))
		or (node.children ~= nil and #node.children > 0)
end

function M.container_path(node)
	if node == nil then
		return nil
	end
	if node.kind == "workspace" then
		return nil
	end
	if node.kind == "project" then
		local first = node.children and node.children[1]
		return first and first.path or nil
	end
	if is_container(node) then
		return node.path
	end
	return node.parent and node.parent.path or nil
end

local function is_node_list(value)
	return type(value) == "table" and value[1] ~= nil and value.path == nil
end

local function nodes_for(node)
	if node == nil then
		return explorer().selection()
	end
	if is_node_list(node) then
		return node
	end
	return { node }
end

local function class_list(cb)
	local loaded = current_project()
	if loaded == nil then
		cb(nil)
		return
	end
	local cached = class_cache[loaded.dir]
	if cached then
		cb(cached)
		return
	end
	cli.run({ "info", "--classes" }, { cwd = loaded.dir, timeout = 10000 }, function(ok, value)
		if not ok or type(value) ~= "table" or type(value.classes) ~= "table" then
			notify_error(value)
			cb(nil)
			return
		end
		table.sort(value.classes)
		class_cache[loaded.dir] = value.classes
		cb(value.classes)
	end)
end

local function unique_name(existing, desired)
	local taken = {}
	for _, name in ipairs(existing or {}) do
		taken[name:lower()] = true
	end
	if not taken[desired:lower()] then
		return desired
	end
	local index = 2
	while taken[(desired .. " " .. index):lower()] do
		index = index + 1
	end
	return desired .. " " .. index
end

local function run_sequence(items, operation, done)
	local index = 0
	local function step()
		index = index + 1
		if index > #items then
			done()
			return
		end
		operation(items[index], function(ok)
			if ok then
				step()
			else
				done()
			end
		end)
	end
	step()
end

local function string_list(nodes)
	local result = {}
	for _, node in ipairs(nodes or {}) do
		table.insert(result, node.display or node.name or node.path)
	end
	return result
end

function M.create()
	local loaded = current_project()
	if loaded == nil then
		return
	end
	local node = current()
	class_list(function(classes)
		if classes == nil then
			return
		end
		vim.ui.select(classes, { prompt = "Rovue: class for the new instance" }, function(choice)
			if choice == nil then
				return
			end
			vim.ui.input({ prompt = "Rovue: name", default = choice }, function(name)
				name = util.trim(name or "")
				if name == "" then
					return
				end
				local parent = M.container_path(node) or loaded.roots[1] and loaded.roots[1].path
				if parent == nil then
					util.notify("Rovue: no destination folder.", vim.log.levels.WARN)
					return
				end
				cli.run(
					{ "mk", choice, parent, "--Name", name },
					{ cwd = loaded.dir, timeout = 20000 },
					function(ok, value)
						if not ok then
							notify_error(value)
							return
						end
						local created = type(value) == "table" and value.path or nil
						refresh(created)
						if created then
							util.notify(("Created %s."):format(name))
						end
					end
				)
			end)
		end)
	end)
end

function M.rename(node)
	node = node or current()
	if node == nil then
		return
	end
	if node.kind == "project" or node.kind == "workspace" or node.kind == "root" then
		util.notify("Rovue: sync roots cannot be renamed from the explorer.", vim.log.levels.WARN)
		return
	end
	local loaded = current_project()
	local parent = node.parent and node.parent.path
	if loaded == nil or parent == nil then
		return
	end
	vim.ui.input({ prompt = "Rovue: rename " .. node.display, default = node.display }, function(name)
		name = util.trim(name or "")
		if name == "" or name == node.display then
			return
		end
		local target = util.join(parent, name)
		cli.run({ "mv", node.path, target }, { cwd = loaded.dir, timeout = 20000 }, function(ok, value)
			if not ok then
				notify_error(value)
				return
			end
			local moved = type(value) == "table" and value.dst or target
			refresh(moved)
		end)
	end)
end

local function delete_label(node)
	return ("%s\n%s"):format(node.display or node.name, node.path)
end

local function close_buffers(nodes)
	for _, bufnr in ipairs(vim.api.nvim_list_bufs()) do
		if vim.api.nvim_buf_is_loaded(bufnr) then
			local name = vim.api.nvim_buf_get_name(bufnr)
			if name ~= "" then
				for _, node in ipairs(nodes) do
					if tree.is_inside(name, node.path) then
						pcall(vim.api.nvim_buf_delete, bufnr, { force = true })
						break
					end
				end
			end
		end
	end
end

function M.delete(node)
	local loaded = current_project()
	if loaded == nil then
		return
	end
	local nodes = nodes_for(node)
	local deletable = {}
	for _, item in ipairs(nodes) do
		if item.kind ~= "project" and item.kind ~= "workspace" and item.kind ~= "root" then
			table.insert(deletable, item)
		end
	end
	if #deletable == 0 then
		util.notify("Rovue: nothing to delete.", vim.log.levels.WARN)
		return
	end
	local label = #deletable == 1 and delete_label(deletable[1]) or ("%d instances"):format(#deletable)
	if not util.confirm(("Delete %s?\nThis cannot be undone."):format(label), 2) then
		return
	end
	close_buffers(deletable)
	run_sequence(deletable, function(item, done)
		cli.run({ "rm", item.path, "--force" }, { cwd = loaded.dir, timeout = 20000 }, function(ok, value)
			if not ok then
				notify_error(value)
			end
			done(ok)
		end)
	end, function()
		refresh()
	end)
end

function M.duplicate(node)
	local loaded = current_project()
	if loaded == nil then
		return
	end
	local nodes = nodes_for(node)
	local used = {}
	for _, item in ipairs(nodes) do
		if item.kind == "project" or item.kind == "workspace" or item.kind == "root" then
			util.notify("Rovue: sync roots cannot be duplicated.", vim.log.levels.WARN)
			return
		end
	end
	run_sequence(nodes, function(item, done)
		local parent = item.parent and item.parent.path
		if parent == nil then
			done(false)
			return
		end
		local siblings = {}
		for _, sibling in ipairs(item.parent.children or {}) do
			table.insert(siblings, sibling.name)
		end
		local desired = unique_name(siblings, (item.display or item.name) .. " Copy")
		desired = unique_name(used[parent] or {}, desired)
		used[parent] = used[parent] or {}
		table.insert(used[parent], desired)
		cli.run(
			{ "cp", item.path, parent, "--name", desired },
			{ cwd = loaded.dir, timeout = 30000 },
			function(ok, value)
				if not ok then
					notify_error(value)
				end
				done(ok)
			end
		)
	end, function()
		refresh()
	end)
end

function M.copy(node)
	local nodes = nodes_for(node)
	clipboard = { paths = {}, cut = false }
	for _, item in ipairs(nodes) do
		if item.kind ~= "project" and item.kind ~= "workspace" and item.kind ~= "root" then
			table.insert(clipboard.paths, item.path)
		end
	end
	if #clipboard.paths == 0 then
		clipboard = nil
		util.notify("Rovue: sync roots cannot be copied.", vim.log.levels.WARN)
		return
	end
	util.notify(("Copied %d instance(s)."):format(#clipboard.paths))
end

function M.cut(node)
	local nodes = nodes_for(node)
	clipboard = { paths = {}, cut = true }
	for _, item in ipairs(nodes) do
		if item.kind ~= "project" and item.kind ~= "workspace" and item.kind ~= "root" then
			table.insert(clipboard.paths, item.path)
		end
	end
	if #clipboard.paths == 0 then
		clipboard = nil
		util.notify("Rovue: sync roots cannot be cut.", vim.log.levels.WARN)
		return
	end
	util.notify(("Cut %d instance(s)."):format(#clipboard.paths))
end

local function paste_into(target, done)
	local loaded = current_project()
	if loaded == nil or clipboard == nil or #clipboard.paths == 0 then
		util.notify("Rovue: clipboard is empty.", vim.log.levels.WARN)
		if done then
			done()
		end
		return
	end
	local destination = M.container_path(target)
	if destination == nil then
		util.notify("Rovue: this instance cannot contain children.", vim.log.levels.WARN)
		if done then
			done()
		end
		return
	end
	for _, source in ipairs(clipboard.paths) do
		if destination == source or tree.is_inside(destination, source) then
			util.notify("Rovue: an instance cannot be pasted inside itself.", vim.log.levels.WARN)
			if done then
				done()
			end
			return
		end
	end

	local sources = clipboard.paths
	local cut = clipboard.cut
	run_sequence(sources, function(source, next)
		local name = util.basename(source)
		if not cut then
			local siblings = {}
			local handle = (vim.uv or vim.loop).fs_scandir(destination)
			if handle then
				while true do
					local entry = (vim.uv or vim.loop).fs_scandir_next(handle)
					if not entry then
						break
					end
					table.insert(siblings, entry)
				end
			end
			name = unique_name(siblings, name)
		end
		local args = cut and { "mv", source, util.join(destination, name) }
			or { "cp", source, destination, "--name", name }
		cli.run(args, { cwd = loaded.dir, timeout = 60000 }, function(ok, value)
			if not ok then
				notify_error(value)
			end
			next(ok)
		end)
	end, function()
		if cut then
			clipboard = nil
		end
		refresh()
		if done then
			done()
		end
	end)
end

function M.paste(node)
	paste_into(node or current())
end

function M.paste_pick()
	local loaded = current_project()
	if loaded == nil then
		return
	end
	tree.load_all(loaded, function(project_node, all)
		local candidates = {}
		for _, candidate in ipairs(all) do
			if candidate.kind ~= "project" and is_container(candidate) then
				table.insert(candidates, candidate)
			end
		end
		table.sort(candidates, function(left, right)
			return (left.rel or "") < (right.rel or "")
		end)
		vim.ui.select(candidates, {
			prompt = "Rovue: paste into",
			format_item = function(item)
				return item.rel or item.display
			end,
		}, function(choice)
			if choice then
				paste_into(choice)
			end
		end)
	end)
end

function M.move(node)
	local loaded = current_project()
	if loaded == nil then
		return
	end
	local nodes = nodes_for(node)
	if #nodes == 0 then
		return
	end
	local movable = {}
	for _, item in ipairs(nodes) do
		if item.kind ~= "project" and item.kind ~= "workspace" and item.kind ~= "root" then
			table.insert(movable, item)
		end
	end
	if #movable == 0 then
		util.notify("Rovue: sync roots cannot be moved.", vim.log.levels.WARN)
		return
	end
	nodes = movable
	tree.load_all(loaded, function(project_node, all)
		local candidates = {}
		for _, candidate in ipairs(all) do
			if candidate.kind ~= "project" and is_container(candidate) then
				local allowed = true
				for _, item in ipairs(nodes) do
					if candidate == item then
						allowed = false
					elseif item.parent and candidate.path == item.parent.path then
						allowed = false
					elseif tree.is_inside(candidate.path, item.path) then
						allowed = false
					end
				end
				if allowed then
					table.insert(candidates, candidate)
				end
			end
		end
		table.sort(candidates, function(left, right)
			return (left.rel or "") < (right.rel or "")
		end)
		vim.ui.select(candidates, {
			prompt = "Rovue: move to",
			format_item = function(item)
				return item.rel or item.display
			end,
		}, function(choice)
			if choice == nil then
				return
			end
			run_sequence(nodes, function(item, done)
				cli.run(
					{ "mv", item.path, util.join(choice.path, util.basename(item.path)) },
					{ cwd = loaded.dir, timeout = 30000 },
					function(ok, value)
						if not ok then
							notify_error(value)
						end
						done(ok)
					end
				)
			end, function()
				refresh(choice.path)
			end)
		end)
	end)
end

function M.group(className, node)
	local loaded = current_project()
	if loaded == nil then
		return
	end
	local nodes = nodes_for(node)
	if #nodes == 0 then
		return
	end
	local parent = nodes[1].parent
	for _, item in ipairs(nodes) do
		if item.parent ~= parent then
			util.notify("Rovue: select instances that share the same parent.", vim.log.levels.WARN)
			return
		end
	end
	if parent == nil or parent.kind == "project" or parent.kind == "workspace" then
		util.notify("Rovue: select instances inside a sync root to group them.", vim.log.levels.WARN)
		return
	end
	vim.ui.input({
		prompt = ("Rovue: name for the %s"):format(className),
		default = className,
	}, function(name)
		name = util.trim(name or "")
		if name == "" then
			return
		end
		cli.run(
			{ "mk", className, parent.path, "--Name", name },
			{ cwd = loaded.dir, timeout = 20000 },
			function(ok, value)
				if not ok then
					notify_error(value)
					return
				end
				local group_path = type(value) == "table" and value.path or nil
				if group_path == nil then
					return
				end
				run_sequence(nodes, function(item, done)
					cli.run(
						{ "mv", item.path, util.join(group_path, util.basename(item.path)) },
						{ cwd = loaded.dir, timeout = 30000 },
						function(moved, result)
							if not moved then
								notify_error(result)
							end
							done(moved)
						end
					)
				end, function()
					refresh(group_path)
				end)
			end
		)
	end)
end

function M.ungroup(node)
	node = node or current()
	local loaded = current_project()
	if loaded == nil or node == nil then
		return
	end
	if node.class ~= "Folder" and node.class ~= "Model" then
		util.notify("Rovue: only Folder and Model instances can be ungrouped.", vim.log.levels.WARN)
		return
	end
	local function finish()
		if node.children == nil then
			tree.load(node, finish)
			return
		end
		if #node.children == 0 then
			util.notify("Rovue: this group has nothing to ungroup.", vim.log.levels.WARN)
			return
		end
		local parent = node.parent
		if parent == nil then
			return
		end
		for _, child in ipairs(node.children) do
			if util.exists(util.join(parent.path, child.name)) then
				util.notify(
					("Rovue: %s already exists in %s."):format(child.name, parent.display or parent.path),
					vim.log.levels.WARN
				)
				return
			end
		end
		local moved_all = true
		run_sequence(node.children, function(child, done)
			cli.run(
				{ "mv", child.path, util.join(parent.path, child.name) },
				{ cwd = loaded.dir, timeout = 30000 },
				function(moved, result)
					if not moved then
						moved_all = false
						notify_error(result)
					end
					done(moved)
				end
			)
		end, function()
			if not moved_all then
				refresh(parent.path)
				return
			end
			cli.run({ "rm", node.path, "--force" }, { cwd = loaded.dir, timeout = 20000 }, function(removed, result)
				if not removed then
					notify_error(result)
				end
				refresh(parent.path)
			end)
		end)
	end
	finish()
end

function M.insert_model(node)
	local loaded = current_project()
	if loaded == nil then
		return
	end
	local destination = M.container_path(node or current())
	if destination == nil then
		return
	end
	vim.ui.input({ prompt = "Rovue: .rbxm or .rbxmx file", completion = "file" }, function(file)
		file = util.trim(file or "")
		if file == "" then
			return
		end
		file = util.absolute(file, vim.fn.getcwd())
		if not util.is_file(file) then
			util.notify(("Rovue: %s does not exist."):format(file), vim.log.levels.WARN)
			return
		end
		cli.run(
			{ "import", "model", file, "--output", destination },
			{ cwd = loaded.dir, timeout = 120000 },
			function(ok, value)
				if not ok then
					notify_error(value)
					return
				end
				refresh(destination)
			end
		)
	end)
end

local function export(node, xml)
	local loaded = current_project()
	if loaded == nil or node == nil then
		return
	end
	local extension = xml and ".rbxmx" or ".rbxm"
	vim.ui.input({
		prompt = "Rovue: output file",
		default = (node.display or "model") .. extension,
		completion = "file",
	}, function(output)
		output = util.trim(output or "")
		if output == "" then
			return
		end
		output = util.absolute(output, vim.fn.getcwd())
		local wrapper = util.join(vim.fn.tempname(), "rovue-export")
		local staged = util.join(wrapper, util.basename(node.path))
		if not util.copy_dir(node.path, staged) then
			util.remove_dir(wrapper)
			util.notify("Rovue: could not stage the instance for export.", vim.log.levels.ERROR)
			return
		end
		local args = { "build", "--path", wrapper, "--output", output, "--target", "model" }
		if xml then
			table.insert(args, "--xml")
		end
		cli.run(args, { cwd = loaded.dir, timeout = 120000 }, function(ok, value)
			util.remove_dir(wrapper)
			if not ok then
				notify_error(value)
				return
			end
			util.notify(("Exported to %s."):format(output))
		end)
	end)
end

function M.export_menu(node)
	node = node or current()
	if node == nil then
		return
	end
	if node.kind == "project" or node.kind == "workspace" then
		util.notify("Rovue: select a root or instance to export.", vim.log.levels.WARN)
		return
	end
	vim.ui.select({ "Binary (.rbxm)", "XML (.rbxmx)" }, { prompt = "Rovue: export format" }, function(choice)
		if choice == nil then
			return
		end
		export(node, choice:find("XML", 1, true) ~= nil)
	end)
end

function M.copy_path(node, absolute)
	local nodes = nodes_for(node)
	local values = {}
	for _, item in ipairs(nodes) do
		table.insert(values, absolute and item.path or (item.rel or item.path))
	end
	local value = table.concat(values, "\n")
	local register = vim.fn.has("clipboard") == 1 and "+" or '"'
	vim.fn.setreg(register, value)
	util.notify(("Copied %s."):format(absolute and "absolute path" or "relative path"))
end

function M.details(node)
	node = node or current()
	if node == nil then
		return
	end
	util.notify(table.concat({
		("%s  [%s]"):format(node.display or node.name, node.class or "?"),
		"Path: " .. (node.path or ""),
		"Relative: " .. (node.rel or ""),
		"Storage: " .. (node.name or ""),
		"Script: " .. (node.has_init and "yes" or "no"),
		"Meta: " .. (node.has_meta and "yes" or "no"),
	}, "\n"))
end

function M.selection_summary()
	return string_list(explorer().selection())
end

return M
