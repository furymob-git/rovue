local M = {}

local api = vim.api
local cli = require("rovue.cli")
local project = require("rovue.project")
local util = require("rovue.util")

local ns = api.nvim_create_namespace("rovue.diagnostics")
local cache = {}
local running = {}

local severity = {
	error = vim.diagnostic.severity.ERROR,
	warning = vim.diagnostic.severity.WARN,
	info = vim.diagnostic.severity.INFO,
}

local quickfix_type = {
	error = "E",
	warning = "W",
	info = "I",
}

local function buffer_lines(bufnr)
	if bufnr and api.nvim_buf_is_valid(bufnr) and api.nvim_buf_is_loaded(bufnr) then
		return api.nvim_buf_get_lines(bufnr, 0, -1, false)
	end
	return nil
end

local function file_lines(path)
	local loaded = vim.fn.bufnr(path)
	local lines = buffer_lines(loaded)
	if lines then
		return lines
	end
	return util.read_lines(path) or {}
end

local function locate(lines, anchor)
	if anchor == nil or anchor == "" then
		return 1, 0, 0
	end
	for index, line in ipairs(lines) do
		local start = line:find(anchor, 1, true)
		if start then
			return index, start - 1, start - 1 + #anchor
		end
	end
	return 1, 0, 0
end

local function to_items(report, project_dir)
	local grouped = {}
	local quickfix = {}
	for _, diagnostic in ipairs(report.diagnostics or {}) do
		local absolute = util.absolute(diagnostic.path, project_dir)
		local lines = file_lines(absolute)
		local lnum, col, end_col = locate(lines, diagnostic.anchor)
		local item = {
			bufnr = nil,
			lnum = lnum - 1,
			col = col,
			end_lnum = lnum - 1,
			end_col = end_col,
			message = ("%s (%s)"):format(diagnostic.message, diagnostic.code),
			severity = severity[diagnostic.severity] or vim.diagnostic.severity.INFO,
			source = "rovue",
			code = diagnostic.code,
		}
		grouped[absolute] = grouped[absolute] or {}
		table.insert(grouped[absolute], item)
		table.insert(quickfix, {
			filename = absolute,
			lnum = lnum,
			col = col + 1,
			text = item.message,
			type = quickfix_type[diagnostic.severity] or "I",
		})
	end
	return grouped, quickfix
end

function M.apply(bufnr)
	bufnr = bufnr or api.nvim_get_current_buf()
	local name = api.nvim_buf_get_name(bufnr)
	if name == "" then
		return
	end
	local root = project.find_root(name)
	if root == nil then
		return
	end
	local project_cache = cache[root]
	if project_cache == nil then
		return
	end
	api.nvim_buf_clear_namespace(bufnr, ns, 0, -1)
	local items = project_cache[util.normalize(name)] or {}
	vim.diagnostic.set(ns, bufnr, items, {})
end

function M.apply_all(root)
	for _, bufnr in ipairs(api.nvim_list_bufs()) do
		if api.nvim_buf_is_loaded(bufnr) then
			local name = api.nvim_buf_get_name(bufnr)
			if name ~= "" and project.find_root(name) == root then
				M.apply(bufnr)
			end
		end
	end
end

function M.check(loaded, cb, opts)
	cb = cb or function() end
	opts = opts or {}
	if loaded == nil or loaded.dir == nil then
		cb(nil)
		return
	end
	if running[loaded.dir] then
		return
	end
	running[loaded.dir] = true

	cli.run({ "check" }, { cwd = loaded.dir, timeout = 30000 }, function(ok, value)
		running[loaded.dir] = nil
		if not ok or type(value) ~= "table" then
			util.notify(type(value) == "table" and value.message or "Rovue check failed.", vim.log.levels.ERROR)
			cb(nil)
			return
		end

		local grouped, quickfix = to_items(value, loaded.dir)
		cache[loaded.dir] = grouped
		if opts.quickfix then
			vim.fn.setqflist(quickfix, "r")
		end
		M.apply_all(loaded.dir)
		cb(value)
	end)
end

function M.for_buffer(bufnr, cb)
	local name = api.nvim_buf_get_name(bufnr or 0)
	if name == "" then
		cb(nil)
		return
	end
	local root = project.find_root(name)
	if root == nil then
		cb(nil)
		return
	end
	project.load(root, function(loaded)
		cb(loaded)
	end)
end

function M.setup()
	local config = require("rovue.config").options
	if not config.diagnostics.enabled then
		return
	end
	local group = api.nvim_create_augroup("RovueDiagnostics", { clear = true })

	api.nvim_create_autocmd({ "BufReadPost", "BufEnter" }, {
		group = group,
		callback = function(args)
			M.apply(args.buf)
		end,
	})

	if not config.diagnostics.on_save then
		return
	end

	local pending = {}
	local function schedule(root)
		if pending[root] then
			return
		end
		pending[root] = true
		local timer = (vim.uv or vim.loop).new_timer()
		timer:start(config.diagnostics.debounce or 300, 0, function()
			timer:stop()
			timer:close()
			vim.schedule(function()
				pending[root] = nil
				project.load(root, function(loaded)
					M.check(loaded)
				end)
			end)
		end)
	end

	api.nvim_create_autocmd("BufWritePost", {
		group = group,
		pattern = { "meta.yaml", "rovue.yaml" },
		callback = function(args)
			local name = api.nvim_buf_get_name(args.buf)
			local root = project.find_root(name)
			if root then
				schedule(root)
			end
		end,
	})
end

return M
