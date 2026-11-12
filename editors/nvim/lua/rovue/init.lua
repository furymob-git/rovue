local M = {}

local api = vim.api
local actions = require("rovue.actions")
local cli = require("rovue.cli")
local components = require("rovue.components")
local config = require("rovue.config")
local diagnostics = require("rovue.diagnostics")
local explorer = require("rovue.explorer")
local project = require("rovue.project")
local server = require("rovue.server")
local tree = require("rovue.tree")
local util = require("rovue.util")
local version = require("rovue.version")

local commands = {
	"toggle",
	"open",
	"close",
	"focus",
	"refresh",
	"reveal",
	"find",
	"next",
	"prev",
	"cycle",
	"init",
	"meta",
	"new",
	"create",
	"insert",
	"rename",
	"delete",
	"duplicate",
	"move",
	"copy",
	"cut",
	"paste",
	"group",
	"ungroup",
	"export",
	"serve",
	"start",
	"stop",
	"restart",
	"logs",
	"push",
	"pull",
	"sync",
	"build",
	"check",
	"sourcemap",
	"setup",
	"health",
	"version",
	"help",
}

local function notify(message, level)
	util.notify(message, level)
end

function M.with_project(fn)
	local active = explorer.project()
	if active then
		fn(active)
		return
	end
	project.current(0, function(loaded)
		if loaded == nil then
			notify("Rovue: no rovue.yaml found. Run :Rovue new first.", vim.log.levels.WARN)
			return
		end
		fn(loaded)
	end)
end

local function with_explorer(fn)
	if explorer.is_open() and explorer.current() ~= nil then
		fn()
		return
	end
	explorer.open()
	vim.wait(2000, function()
		return explorer.is_open() and explorer.current() ~= nil
	end, 20)
	fn()
end

local function set_mapping(key, fn, description)
	if key == nil or key == false or key == "" then
		return
	end
	pcall(vim.keymap.set, "n", key, fn, { silent = true, desc = "Rovue: " .. description })
end

function M.set_keymaps()
	local maps = config.options.keymaps
	if maps == nil or maps.enabled == false then
		return
	end
	set_mapping(maps.toggle_explorer, function()
		explorer.toggle()
	end, "toggle explorer")
	set_mapping(maps.focus_explorer, function()
		explorer.focus()
	end, "focus explorer")
	set_mapping(maps.find_instance, function()
		M.find_instance()
	end, "find instance")
	set_mapping(maps.next_instance, function()
		M.jump_instance("next")
	end, "next instance")
	set_mapping(maps.prev_instance, function()
		M.jump_instance("prev")
	end, "previous instance")
	set_mapping(maps.cycle_component, function()
		components.cycle_open(false)
	end, "next component")
	set_mapping(maps.open_init, function()
		components.open_kind("init")
	end, "open init.luau")
	set_mapping(maps.open_meta, function()
		components.open_kind("meta")
	end, "open meta.yaml")
	set_mapping(maps.build, function()
		M.with_project(server.build)
	end, "build")
	set_mapping(maps.check, function()
		M.with_project(function(loaded)
			diagnostics.check(loaded, nil, { quickfix = true })
		end)
	end, "check")
	set_mapping(maps.push, function()
		M.with_project(server.push)
	end, "push")
	set_mapping(maps.pull, function()
		M.with_project(server.pull)
	end, "pull")
	set_mapping(maps.server_menu, function()
		M.with_project(server.menu)
	end, "server menu")
	set_mapping(maps.sourcemap, function()
		M.with_project(server.sourcemap)
	end, "sourcemap")
	set_mapping(maps.help, function()
		M.help()
	end, "help")
end

function M.setup(opts)
	if opts ~= nil or (not M.did_setup and not config.configured) then
		config.setup(opts or {})
	end
	M.set_keymaps()
	if not M.did_setup then
		explorer.setup_autocmds()
		diagnostics.setup()
	end
	M.did_setup = true
	return M
end

local function ensure_setup()
	if not M.did_setup then
		M.setup()
	end
end

--- A pristine `nvim` start: no file, no netrw, no terminal. Only that case
--- opens the explorer automatically, so `nvim src/Foo/init.luau` never steals
--- the editor.
local function startup_buffer()
	local buf = api.nvim_get_current_buf()
	if vim.bo[buf].buftype ~= "" or vim.bo[buf].filetype == "netrw" then
		return false
	end
	local name = api.nvim_buf_get_name(buf)
	if name == "" then
		return true
	end
	local stat = (vim.uv or vim.loop).fs_stat(name)
	return stat ~= nil and stat.type == "directory"
end

--- Install the plugin for a discovered workspace. `opts.projects` lets the
--- VimEnter hook reuse the discovery it already performed.
function M.activate(opts)
	opts = opts or {}
	ensure_setup()
	local projects, workspace_dir = opts.projects, opts.workspace_dir
	if projects == nil then
		projects, workspace_dir = project.resolve(0)
	end
	if projects == nil or #projects == 0 then
		return false
	end
	vim.g.rovue_active = 1
	M.did_activate = true

	local should_open = opts.open
	if should_open == nil then
		should_open = config.options.auto_open and startup_buffer()
	end
	if should_open and not explorer.is_open() then
		explorer.open({
			projects = projects,
			workspace_dir = workspace_dir,
			focus = opts.focus ~= false,
		})
	end
	return true
end

--- Match the VS Code activation events: `workspaceContains:rovue.yaml` and
--- `workspaceContains:**/rovue.yaml`. A workspace without a project stays
--- completely untouched, so no `rovue` keymaps leak into unrelated folders.
function M.maybe_activate(opts)
	opts = opts or {}
	if M.did_activate then
		return true
	end
	if config.options.auto_activate == false or vim.g.rovue_disable_auto == 1 then
		return false
	end
	local projects, workspace_dir = project.resolve(0)
	if projects == nil or #projects == 0 then
		return false
	end
	return M.activate({ projects = projects, workspace_dir = workspace_dir, open = opts.open })
end

function M.status()
	local active = explorer.project()
	if active == nil then
		local name = api.nvim_buf_get_name(0)
		local root = project.find_root(name ~= "" and name or vim.fn.getcwd())
		if root == nil then
			local found = project.discover(vim.fn.getcwd())
			root = found[1]
		end
		if root ~= nil then
			active = project.cached(root)
			if active == nil then
				project.load(root, function() end)
				return "Rovue " .. util.basename(root)
			end
		end
	end
	if active == nil then
		return "Rovue"
	end
	local running = server.is_running()
	return ("Rovue %s%s"):format(active.name or "project", running and " ●" or "")
end

function M.jump_instance(direction)
	local path = api.nvim_buf_get_name(0)
	local current = explorer.is_open() and explorer.current() or nil
	if current then
		path = components.primary(current) or path
		if path == nil or path == "" then
			local origin = explorer.state.origin_buf
			if origin and api.nvim_buf_is_valid(origin) then
				path = api.nvim_buf_get_name(origin)
			end
		end
	end
	if path == nil or path == "" then
		notify("Rovue: open an instance first.", vim.log.levels.WARN)
		return
	end
	components.jump(path, direction, function(target)
		if target == nil then
			notify("Rovue: no other instance to jump to.", vim.log.levels.WARN)
			return
		end
		if explorer.is_open() then
			explorer.open_file(target)
		else
			components.open(target)
		end
	end)
end

function M.find_instance()
	local function choose(all)
		local instances = tree.instances(all)
		if #instances == 0 then
			notify("Rovue: no instances found.", vim.log.levels.WARN)
			return
		end
		table.sort(instances, function(left, right)
			return (left.rel or "") < (right.rel or "")
		end)
		vim.ui.select(instances, {
			prompt = "Rovue: find instance",
			format_item = function(node)
				return ("%s  [%s]"):format(node.rel or node.display, node.class or "?")
			end,
		}, function(choice)
			if choice == nil then
				return
			end
			if explorer.is_open() then
				explorer.reveal(choice.path)
			end
			local target = components.primary(choice)
			if target then
				if explorer.is_open() then
					explorer.open_file(target)
				else
					components.open(target)
				end
			end
		end)
	end

	if explorer.is_open() then
		explorer.all_nodes(function(all)
			choose(all)
		end)
		return
	end
	M.with_project(function(loaded)
		tree.load_all(loaded, function(_, all)
			choose(all)
		end)
	end)
end

function M.new_project(name)
	local args = { "init" }
	if name ~= nil and name ~= "" then
		table.insert(args, name)
	end
	cli.run(args, { cwd = vim.fn.getcwd(), timeout = 20000 }, function(ok, value)
		if not ok then
			notify(type(value) == "table" and value.message or "Rovue init failed.", vim.log.levels.ERROR)
			return
		end
		project.invalidate(vim.fn.getcwd())
		if name ~= nil and name ~= "" then
			local created = type(value) == "table" and value.path or nil
			notify(("Rovue: created %s. Open that folder and run :Rovue."):format(created or name))
			return
		end
		notify("Rovue: project initialized.")
		explorer.open()
	end)
end

local function help_lines()
	local maps = config.options.keymaps
	local lines = {
		"Rovue",
		"",
		"Global",
		("  %-18s toggle explorer (open/focus/close)"):format(maps.toggle_explorer or "-"),
		("  %-18s focus explorer"):format(maps.focus_explorer or "-"),
		("  %-18s find instance"):format(maps.find_instance or "-"),
		("  %-18s next instance"):format(maps.next_instance or "-"),
		("  %-18s previous instance"):format(maps.prev_instance or "-"),
		("  %-18s next component"):format(maps.cycle_component or "-"),
		"  <Tab> / <S-Tab>    next / previous component in an instance",
		"",
		"Explorer",
		"  j/k or <Down>/<Up>       siblings",
		"  h/l or <Left>/<Right>    parent/child",
		"  <CR>                     open init.luau or meta.yaml",
		"  a create   i insert   r rename   d delete   c duplicate",
		"  m move     x cut      y copy     p paste    P paste into",
		"  gm/gf group as Model/Folder   u ungroup   e export",
		"  / filter   f flat     F follow   R refresh   ? help",
		"",
		"Commands",
		"  :Rovue [toggle|open|close|focus|refresh|reveal|find]",
		"  :Rovue [next|prev|cycle|init|meta]",
		"  :Rovue [create|insert|rename|delete|duplicate|move]",
		"  :Rovue [copy|cut|paste|group|ungroup|export]",
		"  :Rovue [serve|start|stop|restart|logs]",
		"  :Rovue [push|pull|sync|build|check|sourcemap]",
		"  :Rovue [new|setup|health|version|help]",
		"",
		"Edit init.luau and meta.yaml directly; there is no property panel.",
	}
	return lines
end

function M.help()
	local lines = help_lines()
	local buf = api.nvim_create_buf(false, true)
	api.nvim_buf_set_lines(buf, 0, -1, false, lines)
	vim.bo[buf].modifiable = false
	vim.bo[buf].bufhidden = "wipe"
	local width = 72
	local height = math.min(#lines, vim.o.lines - 4)
	local win = api.nvim_open_win(buf, true, {
		relative = "editor",
		width = width,
		height = height,
		row = math.max(1, math.floor((vim.o.lines - height) / 2)),
		col = math.max(1, math.floor((vim.o.columns - width) / 2)),
		border = "rounded",
		title = " Rovue ",
		title_pos = "center",
	})
	local function close()
		if api.nvim_win_is_valid(win) then
			api.nvim_win_close(win, true)
		end
	end
	vim.keymap.set("n", "q", close, { buffer = buf, silent = true })
	vim.keymap.set("n", "<Esc>", close, { buffer = buf, silent = true })
end

local function serve_command(loaded, action)
	action = action or "menu"
	if action == "start" then
		server.start(loaded)
	elseif action == "stop" then
		server.stop()
	elseif action == "restart" then
		server.restart(loaded)
	elseif action == "logs" then
		server.focus()
	else
		server.menu(loaded)
	end
end

function M.command(opts)
	ensure_setup()
	local args = vim.split(opts.args or "", "%s+", { trimempty = true })
	local sub = args[1] or "toggle"

	if sub == "toggle" or sub == "explorer" then
		explorer.toggle()
	elseif sub == "open" then
		explorer.open()
	elseif sub == "close" then
		explorer.close()
	elseif sub == "focus" then
		explorer.focus()
	elseif sub == "refresh" then
		explorer.reload()
	elseif sub == "reveal" then
		if explorer.is_open() then
			explorer.reveal_current()
		else
			explorer.open({ reveal = true })
		end
	elseif sub == "find" then
		M.find_instance()
	elseif sub == "next" then
		M.jump_instance("next")
	elseif sub == "prev" then
		M.jump_instance("prev")
	elseif sub == "cycle" or sub == "component" then
		components.cycle_open(args[2] == "prev")
	elseif sub == "init" then
		components.open_kind("init")
	elseif sub == "meta" then
		components.open_kind("meta")
	elseif sub == "new" then
		M.new_project(args[2])
	elseif sub == "create" or sub == "add" then
		with_explorer(actions.create)
	elseif sub == "insert" then
		with_explorer(actions.insert_model)
	elseif sub == "rename" then
		with_explorer(actions.rename)
	elseif sub == "delete" or sub == "remove" then
		with_explorer(actions.delete)
	elseif sub == "duplicate" then
		with_explorer(actions.duplicate)
	elseif sub == "move" then
		with_explorer(actions.move)
	elseif sub == "copy" then
		with_explorer(actions.copy)
	elseif sub == "cut" then
		with_explorer(actions.cut)
	elseif sub == "paste" then
		with_explorer(actions.paste)
	elseif sub == "group" then
		with_explorer(function()
			actions.group((args[2] or "model"):lower() == "folder" and "Folder" or "Model")
		end)
	elseif sub == "ungroup" then
		with_explorer(actions.ungroup)
	elseif sub == "export" then
		with_explorer(actions.export_menu)
	elseif sub == "serve" then
		M.with_project(function(loaded)
			serve_command(loaded, args[2])
		end)
	elseif sub == "start" or sub == "stop" or sub == "restart" or sub == "logs" then
		M.with_project(function(loaded)
			serve_command(loaded, sub)
		end)
	elseif sub == "push" then
		M.with_project(server.push)
	elseif sub == "pull" then
		M.with_project(server.pull)
	elseif sub == "sync" then
		M.with_project(function(loaded)
			local direction = args[2] or "to-studio"
			cli.run({ "sync", "--direction", direction }, { cwd = loaded.dir, timeout = 90000 }, function(ok, value)
				if not ok then
					notify(type(value) == "table" and value.message or "Rovue sync failed.", vim.log.levels.ERROR)
					return
				end
				notify(("Rovue: synced %s."):format(direction))
			end)
		end)
	elseif sub == "build" then
		M.with_project(server.build)
	elseif sub == "check" then
		M.with_project(function(loaded)
			diagnostics.check(loaded, nil, { quickfix = true })
			notify("Rovue: checking the project…")
		end)
	elseif sub == "sourcemap" then
		M.with_project(server.sourcemap)
	elseif sub == "health" then
		vim.cmd("checkhealth rovue")
	elseif sub == "version" then
		notify(("Rovue.nvim %s"):format(version.version))
		cli.version(vim.fn.getcwd(), function(remote)
			if remote then
				notify(("Rovue CLI %s"):format(remote))
			end
		end)
	elseif sub == "help" or sub == "setup" then
		M.help()
	else
		notify(("Rovue: unknown command '%s'. Try :Rovue help."):format(sub), vim.log.levels.WARN)
	end
end

function M.complete(arglead, cmdline, _)
	local args = vim.split(cmdline, "%s+", { trimempty = true })
	local sub = args[1]
	if sub == "Rovue" or sub == "rovue" then
		sub = args[2]
	end
	if sub ~= nil then
		local options = nil
		if sub == "serve" then
			options = { "menu", "start", "stop", "restart", "logs" }
		elseif sub == "sync" then
			options = { "to-studio", "to-disk" }
		elseif sub == "group" then
			options = { "model", "folder" }
		elseif sub == "cycle" or sub == "component" then
			options = { "next", "prev" }
		end
		if options then
			return vim.tbl_filter(function(option)
				return option:sub(1, #arglead) == arglead
			end, options)
		end
	end
	return vim.tbl_filter(function(command)
		return command:sub(1, #arglead) == arglead
	end, commands)
end

return M
