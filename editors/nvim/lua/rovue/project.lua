local M = {}

local cli = require("rovue.cli")
local util = require("rovue.util")

local cache = {}
local loading = {}

local function start_dir(start)
	if start == nil or start == "" then
		return vim.fn.getcwd()
	end
	if util.is_file(start) then
		return util.dirname(start)
	end
	return util.normalize(start)
end

local function has_config(dir)
	return util.is_file(util.join(dir, "rovue.yaml")) or util.is_file(util.join(dir, "rovue.json"))
end

--- True when `path` is `dir` or lives below it.
local function is_within(path, dir)
	path = util.normalize(path)
	dir = util.normalize(dir)
	if path == nil or dir == nil then
		return false
	end
	if util.case_insensitive then
		path = path:lower()
		dir = dir:lower()
	end
	if path == dir then
		return true
	end
	local prefix = dir
	if prefix:sub(-1) ~= "/" then
		prefix = prefix .. "/"
	end
	return path:sub(1, #prefix) == prefix
end

--- Nearest directory holding `rovue.yaml` or `rovue.json`, or nil.
function M.find_root(start)
	local dir = start_dir(start)
	local found = vim.fs.find({ "rovue.yaml", "rovue.json" }, {
		upward = true,
		path = dir,
		type = "file",
	})
	local first = found and found[1]
	if not first then
		return nil
	end
	return util.dirname(first)
end

--- Directories below `start` that hold a `rovue.yaml`, the way the VS Code
--- extension activates on `workspaceContains:**/rovue.yaml`.
---
--- Discovery is git-style: a project stops the walk, so nested projects are
--- not reported. Hidden and build directories are skipped. Results keep the
--- workspace root first, then alphabetical order.
function M.discover(start, opts)
	opts = opts or {}
	local config = require("rovue.config").options
	local limits = config.project or {}
	local depth = opts.depth or limits.discovery_depth or 2
	local limit = opts.limit or limits.discovery_limit or 1024
	local ignored = {}
	for _, name in ipairs(opts.ignored or limits.discovery_ignored or {}) do
		ignored[name] = true
	end

	local root = start_dir(start)
	local results = {}
	local visited = 0

	local function walk(dir, level)
		if visited >= limit then
			return
		end
		visited = visited + 1

		if has_config(dir) then
			table.insert(results, util.normalize(dir))
			return
		end
		if level >= depth then
			return
		end

		local handle = (vim.uv or vim.loop).fs_scandir(dir)
		if handle == nil then
			return
		end
		local names = {}
		while true do
			local name, kind = (vim.uv or vim.loop).fs_scandir_next(handle)
			if name == nil then
				break
			end
			if
				name:sub(1, 1) ~= "."
				and not ignored[name]
				and (kind == "directory" or (kind == nil and util.is_dir(util.join(dir, name))))
			then
				table.insert(names, name)
			end
		end
		table.sort(names)
		for _, name in ipairs(names) do
			walk(util.join(dir, name), level + 1)
		end
	end

	walk(root, 0)
	return results
end

--- Projects for the current editor session.
---
--- A file inside a project wins when it is unrelated to the working directory.
--- When the working directory is an ancestor (the usual multi-project
--- workspace), every project below it is returned so the explorer can show
--- the same folders as VS Code.
---
--- Returns `(roots, workspace_dir)`.
function M.resolve(bufnr)
	local name = vim.api.nvim_buf_get_name(bufnr or 0)
	local cwd = vim.fn.getcwd()
	if name ~= "" and not util.is_dir(name) then
		local nearest = M.find_root(name)
		if nearest ~= nil then
			if is_within(nearest, cwd) then
				local found = M.discover(cwd)
				if #found > 0 then
					return found, util.normalize(cwd)
				end
			end
			return { util.normalize(nearest) }, util.normalize(nearest)
		end
	end
	return M.discover(cwd), util.normalize(cwd)
end

function M.cached(root)
	if root == nil then
		return nil
	end
	return cache[util.normalize(root)]
end

local function normalize_project(project, root)
	project.dir = util.absolute(project.dir or root, root)
	project.root = project.root or "src"
	project.port = project.port or 7683
	project.mode = project.mode or "bidirectional"
	project.priority = project.priority or "ask"
	project.roots = project.roots or {}

	for _, rule in ipairs(project.roots) do
		rule.src = rule.src or project.root
		rule.path = util.absolute(rule.path or rule.src, project.dir)
		rule.name = rule.name or util.basename(rule.path)
		rule.displayName = rule.displayName or rule.name
		rule.className = rule.className or "Folder"
	end

	return project
end

function M.load(root, cb)
	cb = cb or function() end
	root = util.normalize(root)
	local key = root

	if cache[key] then
		cb(cache[key])
		return
	end
	if loading[key] then
		table.insert(loading[key], cb)
		return
	end
	loading[key] = { cb }

	cli.run({ "info", "--project" }, { cwd = root, timeout = 8000 }, function(ok, value)
		local callbacks = loading[key] or {}
		loading[key] = nil

		if ok and type(value) == "table" and type(value.project) == "table" then
			local project = normalize_project(value.project, root)
			cache[key] = project
			for _, fn in ipairs(callbacks) do
				fn(project)
			end
			return
		end

		-- Keep the explorer usable with an older CLI or a broken config. The
		-- error is attached so `:Rovue` and the explorer can surface it.
		local fallback = normalize_project({
			dir = root,
			name = util.basename(root),
			root = "src",
			port = 7683,
			mode = "bidirectional",
			priority = "ask",
			error = type(value) == "table" and value.message or nil,
			roots = {
				{
					name = util.basename(root),
					src = "src",
					path = util.join(root, "src"),
					target = "game",
				},
			},
		}, root)
		cache[key] = fallback
		for _, fn in ipairs(callbacks) do
			fn(fallback)
		end

		if fallback.error then
			vim.schedule(function()
				util.notify(fallback.error, vim.log.levels.WARN)
			end)
		end
	end)
end

function M.current(bufnr, cb)
	local name = vim.api.nvim_buf_get_name(bufnr or 0)
	local root = M.find_root(name ~= "" and name or vim.fn.getcwd())
	if not root then
		-- A workspace root often has no `rovue.yaml` itself. Falling back to
		-- discovery keeps `:Rovue` and global commands working from there.
		local found = M.discover(vim.fn.getcwd())
		root = found[1]
	end
	if not root then
		cb(nil)
		return
	end
	M.load(root, cb)
end

--- Load several project roots, preserving input order.
function M.load_many(roots, cb)
	cb = cb or function() end
	if roots == nil or #roots == 0 then
		cb({})
		return
	end
	local loaded = {}
	local pending = #roots
	for index, root in ipairs(roots) do
		M.load(root, function(project)
			loaded[index] = project
			pending = pending - 1
			if pending == 0 then
				cb(loaded)
			end
		end)
	end
end

function M.invalidate(root)
	if root == nil then
		return
	end
	cache[util.normalize(root)] = nil
end

function M.reload(root, cb)
	M.invalidate(root)
	M.load(root, cb)
end

return M
