local M = {}

local cli = require("rovue.cli")
local project = require("rovue.project")
local server = require("rovue.server")
local util = require("rovue.util")

local function version_string()
	local version = vim.version()
	return ("%d.%d.%d"):format(version.major, version.minor, version.patch)
end

local function sync_run(args, cwd, timeout)
	if vim.system == nil then
		return nil
	end
	local ok, result = pcall(function()
		return vim.system(args, { cwd = cwd, text = true }):wait(timeout or 3000)
	end)
	if not ok then
		return nil
	end
	return result
end

function M.check()
	vim.health.start("rovue")

	if vim.fn.has("nvim-0.10") == 1 then
		vim.health.ok("Neovim " .. version_string() .. " (vim.system is available)")
	else
		vim.health.error("Neovim 0.10 or newer is required")
	end

	local root = project.find_root(vim.fn.getcwd())
	local exe = cli.executable(root or vim.fn.getcwd())
	if vim.fn.executable(exe) == 1 or util.is_file(exe) then
		vim.health.ok("Rovue executable: " .. exe)
	else
		vim.health.error("Rovue executable not found (install it or set `executable`)")
	end

	local version = sync_run({ exe, "--json", "info", "--version" }, root or vim.fn.getcwd(), 3000)
	if version and version.code == 0 then
		local parsed = cli.parse(version.stdout or "")
		if parsed and parsed.version then
			vim.health.ok("Rovue CLI version: " .. parsed.version)
		end
	else
		vim.health.warn("Could not read the Rovue CLI version")
	end

	if root == nil then
		vim.health.warn("No rovue.yaml found from " .. vim.fn.getcwd())
		return
	end
	vim.health.ok("Project: " .. root)

	local port = 7683
	local project_info = sync_run({ exe, "--json", "info", "--project" }, root, 5000)
	if project_info and project_info.code == 0 then
		local parsed = cli.parse(project_info.stdout or "")
		if parsed and parsed.project then
			port = parsed.project.port or port
			vim.health.ok(("Project name: %s (root %s)"):format(parsed.project.name, parsed.project.root))
			vim.health.info(("Port: %s, mode: %s"):format(parsed.project.port, parsed.project.mode))
		end
	else
		vim.health.warn("Could not resolve the project with `rovue info --project`")
	end

	local check = sync_run({ exe, "--json", "check" }, root, 15000)
	if check and check.code == 0 then
		local parsed = cli.parse(check.stdout or "")
		if parsed and parsed.counts then
			local counts = parsed.counts
			local message = ("rovue check: %d error(s), %d warning(s), %d info"):format(
				counts.errors or 0,
				counts.warnings or 0,
				counts.infos or 0
			)
			if (counts.errors or 0) > 0 then
				vim.health.error(message)
			elseif (counts.warnings or 0) > 0 then
				vim.health.warn(message)
			else
				vim.health.ok(message)
			end
		end
	else
		vim.health.warn("Could not run `rovue check`")
	end

	local open = false
	local done = false
	server.probe(port, function(result)
		open = result
		done = true
	end)
	vim.wait(500, function()
		return done
	end, 20)
	if open then
		vim.health.ok(("Server port %d is in use (a Rovue server is listening)"):format(port))
	else
		vim.health.info(("Server port %d is free"):format(port))
	end

	if vim.fn.executable("luau-lsp") == 1 then
		vim.health.ok("luau-lsp found")
	else
		vim.health.info("luau-lsp not found (optional, for Luau language features)")
	end
	if util.is_file(util.join(root, "sourcemap.json")) then
		vim.health.ok("sourcemap.json present")
	else
		vim.health.info("sourcemap.json missing (run :Rovue sourcemap for luau-lsp)")
	end
end

return M
