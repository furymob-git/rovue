local M = {}

local api = vim.api
local uv = vim.uv or vim.loop
local cli = require("rovue.cli")
local diagnostics = require("rovue.diagnostics")
local util = require("rovue.util")

local state = {
	job = nil,
	buf = nil,
	win = nil,
	project = nil,
}

M.state = state

local function notify_error(value)
	util.notify(type(value) == "table" and value.message or tostring(value), vim.log.levels.ERROR)
end

function M.is_running()
	if state.job == nil then
		return false
	end
	local result = vim.fn.jobwait({ state.job }, 0)
	return result[1] == -1
end

function M.probe(port, cb)
	local tcp = uv.new_tcp()
	local finished = false
	local function finish(open)
		if finished then
			return
		end
		finished = true
		pcall(tcp.close, tcp)
		vim.schedule(function()
			cb(open)
		end)
	end
	tcp:connect("127.0.0.1", port or 7683, function(err)
		finish(err == nil)
	end)
	vim.defer_fn(function()
		finish(false)
	end, 400)
end

local function focus_terminal()
	if state.win and api.nvim_win_is_valid(state.win) then
		api.nvim_set_current_win(state.win)
		return true
	end
	return false
end

local function start_now(project)
	vim.cmd("botright split")
	local win = api.nvim_get_current_win()
	local buf = api.nvim_create_buf(false, true)
	vim.bo[buf].bufhidden = "hide"
	api.nvim_win_set_buf(win, buf)

	local exe = cli.executable(project.dir)
	local job = vim.fn.jobstart({ exe, "serve" }, {
		cwd = project.dir,
		term = true,
		on_exit = function(_, code)
			if state.job == job then
				state.job = nil
			end
			if state.buf == buf then
				state.buf = nil
			end
			vim.schedule(function()
				util.notify(
					("Rovue server stopped (exit %d)."):format(code),
					code == 0 and vim.log.levels.INFO or vim.log.levels.WARN
				)
			end)
		end,
	})

	if job <= 0 then
		util.notify("Rovue: could not start the server.", vim.log.levels.ERROR)
		return
	end
	state.job = job
	state.buf = buf
	state.win = win
	state.project = project
	util.notify(("Rovue server started on port %d."):format(project.port or 7683))
end

function M.start(project)
	if project == nil then
		return
	end
	if M.is_running() then
		focus_terminal()
		return
	end
	M.probe(project.port, function(open)
		if open then
			util.notify(
				("A Rovue server is already listening on port %d (started outside Neovim)."):format(
					project.port or 7683
				),
				vim.log.levels.WARN
			)
			return
		end
		start_now(project)
	end)
end

function M.stop()
	if not M.is_running() then
		util.notify("Rovue: no server started by this Neovim instance.", vim.log.levels.WARN)
		return
	end
	vim.fn.jobstop(state.job)
	state.job = nil
end

function M.restart(project)
	if M.is_running() then
		local job = state.job
		vim.fn.jobstop(job)
		vim.fn.jobwait({ job }, 1000)
		state.job = nil
	end
	vim.defer_fn(function()
		M.start(project)
	end, 100)
end

function M.focus()
	if not focus_terminal() then
		util.notify("Rovue: no server terminal in this Neovim instance.", vim.log.levels.WARN)
	end
end

function M.menu(project)
	local items = {
		"Start server",
		"Stop server",
		"Restart server",
		"Show server logs",
		"Push (disk → Studio)",
		"Pull (Studio → disk)",
		"Check project",
		"Build",
		"Generate sourcemap",
	}
	vim.ui.select(items, { prompt = "Rovue" }, function(choice)
		if choice == nil then
			return
		end
		if choice == "Start server" then
			M.start(project)
		elseif choice == "Stop server" then
			M.stop()
		elseif choice == "Restart server" then
			M.restart(project)
		elseif choice == "Show server logs" then
			M.focus()
		elseif choice == "Push (disk → Studio)" then
			M.push(project)
		elseif choice == "Pull (Studio → disk)" then
			M.pull(project)
		elseif choice == "Check project" then
			diagnostics.check(project)
		elseif choice == "Build" then
			M.build(project)
		elseif choice == "Generate sourcemap" then
			M.sourcemap(project)
		end
	end)
end

function M.push(project)
	if project == nil then
		return
	end
	util.notify("Rovue: pushing disk to Studio…")
	cli.run({ "push" }, { cwd = project.dir, timeout = 90000 }, function(ok, value)
		if not ok then
			notify_error(value)
			return
		end
		util.notify("Rovue: disk pushed to Studio.")
		local explorer = require("rovue.explorer")
		if explorer.is_open() then
			explorer.refresh()
		end
	end)
end

function M.pull(project)
	if project == nil then
		return
	end
	util.notify("Rovue: pulling Studio to disk…")
	cli.run({ "pull" }, { cwd = project.dir, timeout = 90000 }, function(ok, value)
		if not ok then
			notify_error(value)
			return
		end
		util.notify("Rovue: Studio pulled to disk.")
		local explorer = require("rovue.explorer")
		if explorer.is_open() then
			explorer.refresh()
		end
	end)
end

function M.build(project)
	if project == nil then
		return
	end
	vim.ui.select({ "Place (.rbxl)", "Model (.rbxm)" }, { prompt = "Rovue: build target" }, function(target)
		if target == nil then
			return
		end
		local is_place = target:find("Place", 1, true) ~= nil
		vim.ui.select({ "Binary", "XML" }, { prompt = "Rovue: format" }, function(format)
			if format == nil then
				return
			end
			local extension = is_place and ".rbxl" or ".rbxm"
			if format == "XML" then
				extension = is_place and ".rbxlx" or ".rbxmx"
			end
			local default = util.join(project.dir, "build", (project.name or "place") .. extension)
			vim.ui.input({ prompt = "Rovue: output file", default = default, completion = "file" }, function(output)
				output = util.trim(output or "")
				if output == "" then
					return
				end
				output = util.absolute(output, vim.fn.getcwd())
				vim.fn.mkdir(util.dirname(output), "p")
				local args = {
					"build",
					"--path",
					util.join(project.dir, project.root or "src"),
					"--output",
					output,
					"--target",
					is_place and "place" or "model",
				}
				if format == "XML" then
					table.insert(args, "--xml")
				end
				cli.run(args, { cwd = project.dir, timeout = 120000 }, function(ok, value)
					if not ok then
						notify_error(value)
						return
					end
					util.notify(("Built %s."):format(output))
				end)
			end)
		end)
	end)
end

function M.sourcemap(project)
	if project == nil then
		return
	end
	cli.run({ "sourcemap" }, { cwd = project.dir, timeout = 120000 }, function(ok, value)
		if not ok then
			notify_error(value)
			return
		end
		util.notify("Rovue: sourcemap.json generated.")
	end)
end

return M
