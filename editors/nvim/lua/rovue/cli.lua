local M = {}

local config = require("rovue.config")
local util = require("rovue.util")

local uv = vim.uv or vim.loop

local function candidates(cwd)
	local name = util.is_windows() and "rovue.exe" or "rovue"
	local list = {}
	if cwd and cwd ~= "" then
		table.insert(list, util.join(cwd, "bin", name))
		table.insert(list, util.join(cwd, "target", "release", name))
		table.insert(list, util.join(cwd, "target", "debug", name))
	end
	table.insert(list, util.join(vim.fn.expand("~"), ".cargo", "bin", name))
	return list
end

function M.executable(cwd)
	local configured = config.options.executable
	if type(configured) == "string" and configured ~= "" then
		return configured
	end

	local on_path = vim.fn.exepath("rovue")
	if on_path ~= "" then
		return on_path
	end

	for _, candidate in ipairs(candidates(cwd)) do
		if util.is_file(candidate) then
			return candidate
		end
	end

	return "rovue"
end

function M.available(cwd)
	local exe = M.executable(cwd)
	return vim.fn.executable(exe) == 1 or util.is_file(exe)
end

function M.parse(text)
	if text == nil then
		return nil
	end
	local trimmed = util.trim(text)
	if trimmed == "" then
		return nil
	end
	local decoder = vim.json and vim.json.decode or vim.fn.json_decode
	local ok, value = pcall(decoder, trimmed)
	if ok then
		return value
	end
	return nil
end

--- Run a Rovue command asynchronously.
---
--- `args` excludes the global `--json` flag; it is added unless `opts.json`
--- is false. The callback always runs on the main loop and receives
--- `(ok, value)` where `value` is the decoded JSON or `{ message = ... }`.
function M.run(args, opts, cb)
	opts = opts or {}
	cb = cb or function() end

	if vim.system == nil then
		vim.schedule(function()
			cb(false, { message = "Rovue for Neovim requires Neovim 0.10 or newer." })
		end)
		return nil
	end

	local cwd = opts.cwd or vim.fn.getcwd()
	local exe = opts.executable or M.executable(cwd)
	local argv = { exe }
	if opts.json ~= false then
		table.insert(argv, "--json")
	end
	vim.list_extend(argv, args)

	if M.runner then
		return M.runner(argv, opts, cb)
	end

	local done = false
	local timer = nil
	local handle = nil

	local function finish(ok, value)
		if done then
			return
		end
		done = true
		if timer then
			pcall(timer.stop, timer)
			pcall(timer.close, timer)
			timer = nil
		end
		vim.schedule(function()
			cb(ok, value)
		end)
	end

	local ok, system_handle = pcall(vim.system, argv, { cwd = cwd, text = true }, function(obj)
		if done then
			return
		end
		local stdout = obj.stdout or ""
		local stderr = obj.stderr or ""

		if obj.code ~= 0 then
			local parsed = M.parse(stdout)
			local message = nil
			if type(parsed) == "table" then
				message = parsed.error or parsed.message
			end
			message = message or stderr or stdout
			message = util.trim(message or "")
			if message == "" then
				message = ("rovue exited with code %d"):format(obj.code)
			end
			finish(false, { message = message, code = obj.code })
			return
		end

		local parsed = M.parse(stdout)
		if parsed == nil then
			local detail = stderr ~= "" and (" " .. util.trim(stderr)) or ""
			finish(false, {
				message = ('Rovue returned invalid JSON for "%s".%s'):format(table.concat(args, " "), detail),
			})
			return
		end
		if type(parsed) == "table" and parsed.status == "error" then
			finish(false, { message = parsed.error or parsed.message or "Rovue command failed." })
			return
		end
		finish(true, parsed)
	end)

	if not ok then
		finish(false, { message = tostring(system_handle) })
		return nil
	end
	handle = system_handle

	local timeout = opts.timeout or 15000
	if timeout > 0 then
		timer = uv.new_timer()
		timer:start(timeout, 0, function()
			if done then
				return
			end
			done = true
			if handle then
				pcall(function()
					handle:kill("sigterm")
				end)
			end
			vim.schedule(function()
				cb(false, { message = ("Rovue command timed out: %s"):format(table.concat(args, " ")) })
			end)
		end)
	end

	return {
		cancel = function()
			if done then
				return
			end
			done = true
			if timer then
				pcall(timer.stop, timer)
				pcall(timer.close, timer)
				timer = nil
			end
			if handle then
				pcall(function()
					handle:kill("sigterm")
				end)
			end
		end,
	}
end

function M.version(cwd, cb)
	M.run({ "info", "--version" }, { cwd = cwd, timeout = 5000 }, function(ok, value)
		if ok and type(value) == "table" then
			cb(value.version)
		else
			cb(nil)
		end
	end)
end

return M
