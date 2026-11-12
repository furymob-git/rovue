local config = require("rovue.config")
local explorer = require("rovue.explorer")
local util = require("rovue.util")

return function(T)
	local binary = os.getenv("ROVUE_BIN")
	if binary == nil or binary == "" then
		return
	end

	local root = vim.fn.tempname()
	local map = util.join(root, "src", "Map")
	local tower1 = util.join(map, "Tower-1")
	local tower2 = util.join(map, "Tower-2")
	local script = util.join(map, "Main")
	vim.fn.mkdir(tower1, "p")
	vim.fn.mkdir(tower2, "p")
	vim.fn.mkdir(script, "p")
	vim.fn.writefile({
		"name: Smoke",
		"root: src",
		"tree:",
		"  - name: Map",
		"    src: src/Map",
		"    target: game.Workspace.Map",
	}, util.join(root, "rovue.yaml"))
	vim.fn.writefile({ "ClassName: Folder" }, util.join(map, "meta.yaml"))
	vim.fn.writefile({ "ClassName: Folder", "Name: Tower" }, util.join(tower1, "meta.yaml"))
	vim.fn.writefile({ "ClassName: Folder", "Name: Tower" }, util.join(tower2, "meta.yaml"))
	vim.fn.writefile({ "ClassName: Script" }, util.join(script, "meta.yaml"))
	vim.fn.writefile({ "-- main" }, util.join(script, "init.luau"))

	config.setup({
		executable = binary,
		keymaps = { enabled = false },
		explorer = { follow = false },
	})

	vim.cmd("cd " .. vim.fn.fnameescape(root))
	explorer.open({ follow = false })

	local function wait_for(fn, message)
		local ok = vim.wait(8000, fn, 20)
		T.truthy(ok, message or "timed out")
	end

	wait_for(function()
		return explorer.state.project ~= nil
	end, "project did not load")
	wait_for(function()
		local root_node = explorer.state.project_node and explorer.state.project_node.children[1]
		return root_node ~= nil and root_node.children ~= nil
	end, "sync root did not load")

	T.test("the real CLI drives the explorer", function()
		local root_node = explorer.state.project_node.children[1]
		T.eq(root_node.display, "Map")
		T.eq(#root_node.children, 3)

		local displays = {}
		for _, node in ipairs(root_node.children) do
			displays[node.display .. ":" .. node.name] = true
		end
		T.truthy(displays["Tower:Tower-1"], "duplicate display name for Tower-1")
		T.truthy(displays["Tower:Tower-2"], "duplicate display name for Tower-2")
		T.truthy(displays["Main:Main"], "script instance")
	end)

	T.test("the rendered tree keeps Roblox names and storage hints", function()
		local lines = vim.api.nvim_buf_get_lines(explorer.state.buf, 0, -1, false)
		local text = table.concat(lines, "\n")
		T.truthy(text:find("Tower (Tower-1)", 1, true), "Tower-1 hint")
		T.truthy(text:find("Tower (Tower-2)", 1, true), "Tower-2 hint")
		T.truthy(text:find("Main", 1, true), "Main script")
	end)

	T.test("toggle collapses the focused panel and reopens it", function()
		T.truthy(explorer.is_open())
		T.eq(vim.api.nvim_get_current_win(), explorer.state.win)

		explorer.toggle()
		T.falsy(explorer.is_open(), "toggle should collapse the panel")

		explorer.toggle()
		wait_for(function()
			return explorer.is_open()
				and explorer.state.project_node ~= nil
				and explorer.state.project_node.children[1] ~= nil
				and explorer.state.project_node.children[1].children ~= nil
		end, "toggle did not reopen the tree")
		T.eq(vim.api.nvim_get_current_win(), explorer.state.win)
	end)

	T.test("leaving the panel collapses it", function()
		local other = nil
		for _, win in ipairs(vim.api.nvim_list_wins()) do
			if win ~= explorer.state.win then
				other = win
				break
			end
		end
		T.truthy(other, "the editor window is missing")
		vim.api.nvim_set_current_win(other)
		T.falsy(explorer.is_open(), "WinEnter should collapse the panel")

		explorer.open({ follow = false })
		wait_for(function()
			return explorer.is_open() and explorer.state.project_node ~= nil and #explorer.state.line_to_node > 1
		end, "the panel did not reopen")
	end)

	T.test("Tab cycles init.luau and meta.yaml", function()
		local init = util.join(script, "init.luau")
		local meta = util.join(script, "meta.yaml")
		vim.cmd("edit " .. vim.fn.fnameescape(init))
		require("rovue.components").cycle_open(false)
		T.eq(util.basename(vim.api.nvim_buf_get_name(0)), "meta.yaml")
		require("rovue.components").cycle_open(false)
		T.eq(util.basename(vim.api.nvim_buf_get_name(0)), "init.luau")
		T.truthy(util.is_file(meta))
	end)

	T.test("sibling jumps keep a usable component", function()
		local init = util.join(script, "init.luau")
		local target = nil
		require("rovue.components").jump(init, "next", function(path)
			target = path
		end)
		T.truthy(
			vim.wait(8000, function()
				return target ~= nil
			end, 20),
			"sibling jump timed out"
		)
		T.truthy(util.is_file(target), "sibling target exists")
		T.truthy(util.relative(target, root):find("src/Map", 1, true) == 1)
	end)

	T.test("j/k walk siblings and h/l walk the tree", function()
		local root_node = explorer.state.project_node.children[1]
		explorer.select(explorer.state.project_node)
		explorer.move_next()
		T.eq(explorer.current(), root_node)

		explorer.move_enter()
		wait_for(function()
			return explorer.current() ~= nil and explorer.current() ~= root_node
		end, "l did not enter the first child")
		local child = explorer.current()
		T.eq(child.parent, root_node)

		explorer.move_leave()
		T.eq(explorer.current(), root_node)
	end)

	T.test("create, rename and delete go through the CLI", function()
		local actions = require("rovue.actions")
		local map_node = explorer.state.project_node.children[1]
		explorer.select(map_node)

		local original_select = vim.ui.select
		local original_input = vim.ui.input
		local original_confirm = util.confirm
		vim.ui.select = function(items, opts, on_choice)
			if opts and opts.prompt and opts.prompt:find("class", 1, true) then
				for _, item in ipairs(items) do
					if item == "Folder" then
						on_choice(item)
						return
					end
				end
			end
			on_choice(items[1])
		end
		vim.ui.input = function(opts, on_confirm)
			if opts and opts.prompt and opts.prompt:find("rename", 1, true) then
				on_confirm("Renamed")
				return
			end
			on_confirm(opts and opts.default or "Folder")
		end
		util.confirm = function()
			return true
		end

		local created = util.join(map, "Folder")
		actions.create()
		T.truthy(
			vim.wait(8000, function()
				return util.is_file(util.join(created, "meta.yaml"))
			end, 20),
			"create did not write meta.yaml"
		)

		local renamed = util.join(map, "Renamed")
		actions.rename({
			path = created,
			display = "Folder",
			name = "Folder",
			parent = map_node,
			kind = "instance",
		})
		T.truthy(
			vim.wait(8000, function()
				return util.is_file(util.join(renamed, "meta.yaml"))
			end, 20),
			"rename did not move meta.yaml"
		)

		actions.delete({
			path = renamed,
			display = "Renamed",
			name = "Renamed",
			parent = map_node,
			kind = "instance",
		})
		T.truthy(
			vim.wait(8000, function()
				return not util.exists(renamed)
			end, 20),
			"delete did not remove the folder"
		)

		vim.ui.select = original_select
		vim.ui.input = original_input
		util.confirm = original_confirm
	end)

	T.test("a technical src root is promoted like VS Code", function()
		local hidden_root = vim.fn.tempname()
		local workspace = util.join(hidden_root, "src", "Workspace")
		local players = util.join(hidden_root, "src", "Players")
		vim.fn.mkdir(workspace, "p")
		vim.fn.mkdir(players, "p")
		vim.fn.writefile({ "name: Hidden", "root: src" }, util.join(hidden_root, "rovue.yaml"))
		vim.fn.writefile({ "ClassName: Workspace" }, util.join(workspace, "meta.yaml"))
		vim.fn.writefile({ "ClassName: Players" }, util.join(players, "meta.yaml"))

		explorer.close()
		vim.cmd("edit " .. vim.fn.fnameescape(util.join(hidden_root, "rovue.yaml")))
		explorer.open({ follow = false })
		wait_for(function()
			return explorer.state.project ~= nil
				and explorer.state.project.name == "Hidden"
				and #explorer.state.line_to_node > 1
		end, "promoted project did not load")

		local text = table.concat(vim.api.nvim_buf_get_lines(explorer.state.buf, 0, -1, false), "\n")
		T.falsy(text:find("src", 1, true), "technical src root should be hidden")
		T.truthy(text:find("Workspace", 1, true), "promoted Workspace")
		T.truthy(text:find("Players", 1, true), "promoted Players")

		local project_node = explorer.state.project_node
		T.truthy(project_node.children[1].hidden)
		explorer.select(project_node)
		explorer.move_next()
		T.eq(explorer.current(), project_node.children[1].children[1])
		explorer.move_leave()
		T.eq(explorer.current(), project_node)

		explorer.close()
		vim.fn.delete(hidden_root, "rf")
	end)

	T.test("a workspace lists child projects", function()
		local workspace_dir = vim.fn.tempname()
		local one = util.join(workspace_dir, "one")
		local two = util.join(workspace_dir, "two")
		for _, dir in ipairs({ one, two }) do
			vim.fn.mkdir(util.join(dir, "src", "Shared"), "p")
		end
		vim.fn.writefile({ "name: One", "root: src" }, util.join(one, "rovue.yaml"))
		vim.fn.writefile({ "name: Two", "root: src" }, util.join(two, "rovue.yaml"))
		vim.fn.writefile({ "ClassName: Folder" }, util.join(one, "src", "Shared", "meta.yaml"))
		vim.fn.writefile({ "ClassName: Folder" }, util.join(two, "src", "Shared", "meta.yaml"))

		explorer.close()
		vim.cmd("enew")
		vim.cmd("cd " .. vim.fn.fnameescape(workspace_dir))
		explorer.open({ follow = false })
		wait_for(function()
			return explorer.is_open()
				and explorer.state.projects ~= nil
				and #explorer.state.projects == 2
				and #explorer.state.line_to_node > 1
		end, "workspace projects did not load")

		T.truthy(explorer.state.project_node.hidden, "workspace header is promoted away")
		T.eq(#explorer.state.project_node.children, 2)
		local text = table.concat(vim.api.nvim_buf_get_lines(explorer.state.buf, 0, -1, false), "\n")
		T.truthy(text:find("One", 1, true), "first project")
		T.truthy(text:find("Two", 1, true), "second project")

		explorer.select(explorer.state.project_node.children[2])
		T.eq(explorer.project().name, "Two")

		explorer.close()
		vim.cmd("cd " .. vim.fn.fnameescape(root))
		vim.cmd("enew")
		vim.fn.delete(workspace_dir, "rf")
	end)

	T.after(function()
		explorer.close()
		vim.cmd("cd " .. vim.fn.fnameescape(vim.fn.expand("~")))
		vim.fn.delete(root, "rf")
	end)
end
