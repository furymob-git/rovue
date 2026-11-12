local M = {}

local uv = vim.uv or vim.loop

function M.is_windows()
	return uv.os_uname().sysname == "Windows_NT"
end

M.case_insensitive = M.is_windows() or vim.fn.has("mac") == 1

function M.normalize(path)
	if path == nil or path == "" then
		return path
	end
	return vim.fs.normalize(path)
end

function M.join(...)
	local parts = { ... }
	local filtered = {}
	for _, part in ipairs(parts) do
		if part ~= nil and part ~= "" then
			table.insert(filtered, part)
		end
	end
	if #filtered == 0 then
		return ""
	end
	return vim.fs.normalize(table.concat(filtered, "/"))
end

function M.basename(path)
	return vim.fs.basename(M.normalize(path))
end

function M.dirname(path)
	return vim.fs.dirname(M.normalize(path))
end

function M.absolute(path, base)
	if path == nil or path == "" then
		return M.normalize(base)
	end
	local normalized = M.normalize(path)
	-- `/`, `C:/` and `\\server` are all absolute enough for fs.normalize.
	if normalized:match("^/") or normalized:match("^%a:/") or normalized:match("^//") then
		return normalized
	end
	return M.join(base, normalized)
end

function M.relative(path, root)
	local p = M.normalize(path)
	local r = M.normalize(root)
	if p == nil or r == nil then
		return p or ""
	end
	if p == r then
		return "."
	end
	local prefix = r
	if prefix:sub(-1) ~= "/" then
		prefix = prefix .. "/"
	end
	local matches
	if M.case_insensitive then
		matches = p:sub(1, #prefix):lower() == prefix:lower()
	else
		matches = p:sub(1, #prefix) == prefix
	end
	if matches then
		return p:sub(#prefix + 1)
	end
	return p
end

function M.exists(path)
	return uv.fs_stat(path) ~= nil
end

function M.is_file(path)
	local stat = uv.fs_stat(path)
	return stat ~= nil and stat.type == "file"
end

function M.is_dir(path)
	local stat = uv.fs_stat(path)
	return stat ~= nil and stat.type == "directory"
end

function M.notify(message, level)
	vim.notify(message, level or vim.log.levels.INFO, { title = "Rovue" })
end

function M.confirm(message, default)
	return vim.fn.confirm(message, "&Yes\n&No", default or 2) == 1
end

function M.input(opts, on_confirm)
	vim.ui.input(opts, on_confirm)
end

function M.select(items, opts, on_choice)
	vim.ui.select(items, opts, on_choice)
end

function M.debounce(ms, fn)
	local timer = uv.new_timer()
	return function(...)
		local args = { ... }
		timer:stop()
		timer:start(ms, 0, function()
			timer:stop()
			vim.schedule(function()
				fn(unpack(args))
			end)
		end)
	end
end

function M.copy_dir(source, destination)
	if vim.fn.mkdir(destination, "p") == 0 and not M.is_dir(destination) then
		return false
	end
	local handle = uv.fs_scandir(source)
	if not handle then
		return false
	end
	while true do
		local name, kind = uv.fs_scandir_next(handle)
		if not name then
			break
		end
		local from = M.join(source, name)
		local to = M.join(destination, name)
		if kind == "directory" then
			if not M.copy_dir(from, to) then
				return false
			end
		elseif kind == "file" or kind == "link" then
			local ok, err = uv.fs_copyfile(from, to)
			if not ok then
				M.notify(("Could not copy %s: %s"):format(from, err or "unknown error"), vim.log.levels.ERROR)
				return false
			end
		end
	end
	return true
end

function M.remove_dir(path)
	if path == nil or path == "" then
		return
	end
	pcall(vim.fn.delete, path, "rf")
end

function M.read_lines(path)
	local ok, lines = pcall(vim.fn.readfile, path)
	if not ok then
		return nil
	end
	return lines
end

function M.trim(value)
	return (value:gsub("^%s+", ""):gsub("%s+$", ""))
end

return M
