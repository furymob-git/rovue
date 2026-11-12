local M = {}

local project = require("rovue.project")
local tree = require("rovue.tree")
local util = require("rovue.util")

local order = { "init.luau", "init.lua", "meta.yaml" }

local function directory_of(path)
	path = util.normalize(path)
	if path == nil or path == "" then
		return nil
	end
	if util.is_dir(path) then
		return path
	end
	return util.dirname(path)
end

--- Nearest instance directory for a buffer. A file inside `Bar/` belongs to
--- `Bar` even when `Foo/` above it also has a `meta.yaml`.
function M.instance_root(path)
	local directory = directory_of(path)
	if directory == nil then
		return nil
	end
	local root = project.find_root(directory)
	local stop = root or directory

	while directory and directory ~= "" do
		if util.is_file(util.join(directory, "meta.yaml")) then
			return directory
		end
		if util.is_file(util.join(directory, "init.luau")) or util.is_file(util.join(directory, "init.lua")) then
			return directory
		end
		if directory == stop then
			break
		end
		local parent = util.dirname(directory)
		if parent == directory then
			break
		end
		directory = parent
	end

	return nil
end

function M.components(directory)
	local result = {}
	for _, name in ipairs(order) do
		local path = util.join(directory, name)
		if util.is_file(path) then
			table.insert(result, path)
		end
	end
	return result
end

function M.primary(directory_or_node)
	if type(directory_or_node) == "table" then
		local directory = directory_or_node.path
		if directory == nil then
			return nil
		end
		if directory_or_node.has_init then
			local luau = util.join(directory, "init.luau")
			if util.is_file(luau) then
				return luau
			end
			local lua = util.join(directory, "init.lua")
			if util.is_file(lua) then
				return lua
			end
		end
		if directory_or_node.has_meta then
			local meta = util.join(directory, "meta.yaml")
			if util.is_file(meta) then
				return meta
			end
		end
		return nil
	end

	local directory = directory_of(directory_or_node)
	if directory == nil then
		return nil
	end
	local luau = util.join(directory, "init.luau")
	if util.is_file(luau) then
		return luau
	end
	local lua = util.join(directory, "init.lua")
	if util.is_file(lua) then
		return lua
	end
	local meta = util.join(directory, "meta.yaml")
	if util.is_file(meta) then
		return meta
	end
	return nil
end

function M.current(path)
	return util.basename(path)
end

function M.cycle(path, reverse)
	local directory = M.instance_root(path)
	if directory == nil then
		return nil
	end
	local list = M.components(directory)
	if #list <= 1 then
		return nil
	end
	local current = util.basename(path)
	local index = nil
	for position, candidate in ipairs(list) do
		if util.basename(candidate) == current then
			index = position
			break
		end
	end
	if index == nil then
		return list[1]
	end
	local next_index = reverse and (index - 1) or (index + 1)
	if next_index < 1 then
		next_index = #list
	elseif next_index > #list then
		next_index = 1
	end
	return list[next_index]
end

function M.open(path)
	if path == nil then
		return false
	end
	if not util.is_file(path) then
		util.notify(("Rovue: %s does not exist."):format(path), vim.log.levels.WARN)
		return false
	end
	vim.cmd("edit " .. vim.fn.fnameescape(path))
	return true
end

function M.open_kind(kind)
	local path = vim.api.nvim_buf_get_name(0)
	local directory = M.instance_root(path)
	if directory == nil then
		util.notify("Rovue: this buffer is not inside an instance.", vim.log.levels.WARN)
		return
	end
	local name = kind == "init" and "init.luau" or "meta.yaml"
	local target = util.join(directory, name)
	if not util.is_file(target) and kind == "init" then
		local lua = util.join(directory, "init.lua")
		if util.is_file(lua) then
			target = lua
		end
	end
	M.open(target)
end

function M.cycle_open(reverse)
	local path = vim.api.nvim_buf_get_name(0)
	local target = M.cycle(path, reverse)
	if target then
		M.open(target)
	end
end

function M.setup_buffer(bufnr)
	local path = vim.api.nvim_buf_get_name(bufnr)
	if path == "" then
		return
	end
	local name = util.basename(path)
	local is_component = false
	for _, component in ipairs(order) do
		if component == name then
			is_component = true
			break
		end
	end
	if not is_component then
		return
	end
	if M.instance_root(path) == nil then
		return
	end

	local config = require("rovue.config").options
	local cycle_key = config.components and config.components.cycle
	local reverse_key = config.components and config.components.reverse
	if cycle_key and cycle_key ~= false then
		vim.keymap.set("n", cycle_key, function()
			M.cycle_open(false)
		end, { buffer = bufnr, silent = true, desc = "Rovue: next component" })
	end
	if reverse_key and reverse_key ~= false then
		vim.keymap.set("n", reverse_key, function()
			M.cycle_open(true)
		end, { buffer = bufnr, silent = true, desc = "Rovue: previous component" })
	end
end

local function component_for(node, current_name)
	local directory = node.path
	local same = util.join(directory, current_name)
	if util.is_file(same) then
		return same
	end
	return M.primary(node)
end

--- Next or previous instance in the explorer's depth-first order, keeping the
--- component type when the target instance has it. Callback form because the
--- full hierarchy is loaded through the CLI.

function M.jump(path, direction, cb)
	cb = cb or function() end
	local root = project.find_root(path)
	if root == nil then
		cb(nil)
		return
	end
	project.load(root, function(loaded)
		tree.load_all(loaded, function(project_node, all)
			local current = tree.instance_for_path(project_node, path)
			if current == nil then
				cb(nil)
				return
			end
			local instances = tree.instances(all)
			local index = nil
			for position, node in ipairs(instances) do
				if node == current then
					index = position
					break
				end
			end
			if index == nil or #instances <= 1 then
				cb(nil)
				return
			end
			local step = direction == "prev" and -1 or 1
			for _ = 1, #instances do
				index = index + step
				if index < 1 then
					index = #instances
				elseif index > #instances then
					index = 1
				end
				local target = component_for(instances[index], util.basename(path))
				if target then
					cb(target)
					return
				end
			end
			cb(nil)
		end)
	end)
end

return M
