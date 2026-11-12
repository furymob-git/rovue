local M = {}

local api = vim.api
local actions = require("rovue.actions")
local components = require("rovue.components")
local config = require("rovue.config")
local movement = require("rovue.movement")
local project = require("rovue.project")
local tree = require("rovue.tree")
local util = require("rovue.util")

local ns = api.nvim_create_namespace("rovue.explorer")

local state = {
	buf = nil,
	win = nil,
	prev_win = nil,
	project = nil,
	projects = nil,
	workspace_dir = nil,
	project_node = nil,
	all = nil,
	current = nil,
	line_to_node = {},
	node_to_line = {},
	filter = "",
	flat = false,
	follow = true,
	suppress_leave = false,
	closing = false,
}

M.state = state

local function define_highlights()
	local function hl(name, opts)
		opts.default = true
		api.nvim_set_hl(0, name, opts)
	end
	hl("RovueProject", { link = "Title" })
	hl("RovueRoot", { link = "Directory" })
	hl("RovueFolder", { link = "Directory" })
	hl("RovueScript", { link = "Function" })
	hl("RovueClass", { link = "Comment" })
	hl("RovueHint", { link = "Comment" })
end

define_highlights()

local function is_open()
	return state.win ~= nil
		and api.nvim_win_is_valid(state.win)
		and state.buf ~= nil
		and api.nvim_buf_is_valid(state.buf)
end

function M.is_open()
	return is_open()
end

function M.project()
	return state.project
end

function M.projects()
	return state.projects
end

function M.current()
	return state.current
end

function M.selection()
	if state.current then
		return { state.current }
	end
	return {}
end

function M.nodes_in_range(first, last)
	first = math.max(1, first or 1)
	last = math.min(#state.line_to_node, last or first)
	local result = {}
	for line = first, last do
		local node = state.line_to_node[line]
		if node then
			table.insert(result, node)
		end
	end
	return result
end

local function icon_for(node)
	local has_children = node.children ~= nil and #node.children > 0
	local is_script = node.class == "Script"
		or node.class == "LocalScript"
		or node.class == "ModuleScript"
		or node.has_init
	local container = node.kind == "project" or node.kind == "root" or has_children or (node.has_meta and not is_script)
	if container then
		return node.expanded and "▾" or "▸"
	end
	if node.has_init then
		return "●"
	end
	return "·"
end

local function line_for(node, depth)
	local icon = icon_for(node)
	local text = string.rep("  ", depth) .. icon .. " " .. (node.display or node.name or "?")
	local hint = nil
	if
		config.options.explorer.show_storage_hint
		and node.kind == "instance"
		and node.name
		and node.display
		and node.name ~= node.display
	then
		hint = " (" .. node.name .. ")"
		text = text .. hint
	elseif
		state.projects
		and #state.projects > 1
		and node.kind == "project"
		and node.rel
		and node.rel ~= ""
		and node.rel ~= node.display
		and node.rel ~= node.name
	then
		-- Multi-root workspaces can contain projects with the same declared
		-- name; the relative path disambiguates them.
		hint = " (" .. node.rel .. ")"
		text = text .. hint
	end
	return text, hint
end

local function same_path(left, right)
	left = util.normalize(left)
	right = util.normalize(right)
	if left == nil or right == nil then
		return false
	end
	if util.case_insensitive then
		return left:lower() == right:lower()
	end
	return left == right
end

--- Swap a placeholder project node for its fully loaded twin. The workspace
--- keeps a stable parent while `tree.load_all` works on a detached copy.
local function graft(project_node)
	if state.project_node == nil or state.project_node.kind ~= "workspace" then
		return
	end
	for index, child in ipairs(state.project_node.children or {}) do
		if same_path(child.path, project_node.path) then
			project_node.parent = state.project_node
			project_node.expanded = true
			state.project_node.children[index] = project_node
			if state.current == child then
				state.current = project_node
			end
			return
		end
	end
end

local function active_projects()
	return state.projects or (state.project and { state.project }) or {}
end

local function ensure_all(cb)
	cb = cb or function() end
	if state.all ~= nil then
		cb()
		return
	end
	local projects = active_projects()
	if #projects == 0 then
		cb()
		return
	end
	if #projects == 1 then
		tree.load_all(projects[1], function(project_node, all)
			state.project_node = project_node
			state.all = all
			cb()
		end)
		return
	end

	local pending = #projects
	local all = {}
	for _, loaded in ipairs(projects) do
		tree.load_all(loaded, function(project_node, nodes)
			graft(project_node)
			for _, node in ipairs(nodes) do
				table.insert(all, node)
			end
			pending = pending - 1
			if pending == 0 then
				state.all = all
				cb()
			end
		end)
	end
end

--- Load the whole hierarchy (all projects) for pickers and flat mode.
function M.all_nodes(cb)
	cb = cb or function() end
	ensure_all(function()
		cb(state.all or {}, active_projects())
	end)
end

local function project_for_path(path)
	local best = nil
	for _, loaded in ipairs(active_projects()) do
		if same_path(path, loaded.dir) or tree.is_inside(path, loaded.dir) then
			if best == nil or #loaded.dir > #best.dir then
				best = loaded
			end
		end
	end
	return best
end

local function collect_flat(entries)
	local instances = tree.instances(state.all or {})
	local filter = state.filter:lower()
	for _, node in ipairs(instances) do
		local haystack = ((node.rel or "") .. " " .. (node.display or "") .. " " .. (node.class or "")):lower()
		if filter == "" or haystack:find(filter, 1, true) then
			table.insert(entries, { node = node, depth = 0, flat = true })
		end
	end
end

local function build_entries()
	local entries = {}
	if state.filter ~= "" or state.flat then
		collect_flat(entries)
		return entries
	end

	local function walk(node, depth)
		if node.hidden then
			for _, child in ipairs(node.children or {}) do
				walk(child, depth)
			end
			return
		end
		table.insert(entries, { node = node, depth = depth })
		if node.expanded and node.children then
			for _, child in ipairs(node.children) do
				walk(child, depth + 1)
			end
		end
	end
	if state.project_node then
		walk(state.project_node, 0)
	end
	return entries
end

function M.render()
	if not is_open() then
		return
	end

	if state.filter ~= "" or state.flat then
		-- The full hierarchy is loaded once and rendered as a flat result list.
		ensure_all(function()
			M.render_now()
		end)
		return
	end

	-- Lazy loading: any expanded node without children is fetched once. The
	-- current (collapsed) render stays visible until the callback re-renders.
	if state.project_node then
		local function ensure(node)
			if (node.expanded or node.hidden) and node.children == nil and node.kind ~= "project" then
				tree.load(node, function()
					M.render()
				end)
			end
			if node.children and (node.expanded or node.hidden) then
				for _, child in ipairs(node.children) do
					ensure(child)
				end
			end
		end
		ensure(state.project_node)
	end

	M.render_now()
end

function M.render_now()
	if not is_open() then
		return
	end

	local entries = build_entries()
	local lines = {}
	local hints = {}
	state.line_to_node = {}
	state.node_to_line = {}

	for index, entry in ipairs(entries) do
		local node = entry.node
		local text
		local hint = nil
		if entry.flat then
			text = node.rel or node.display or node.path
			local icon = node.has_init and "●" or "·"
			text = icon .. " " .. text
		else
			text, hint = line_for(node, entry.depth)
		end

		table.insert(lines, text)
		hints[index] = hint
		state.line_to_node[index] = node
		state.node_to_line[node.path] = index
	end

	vim.bo[state.buf].modifiable = true
	api.nvim_buf_set_lines(state.buf, 0, -1, false, lines)
	vim.bo[state.buf].modifiable = false
	api.nvim_buf_clear_namespace(state.buf, ns, #lines, -1)

	-- Re-add extmarks after the line replacement; set_lines clears them.
	-- The loop above ran before set_lines, so apply again now.
	for index, entry in ipairs(entries) do
		local node = entry.node
		local text = lines[index]
		local hl = "RovueFolder"
		if node.kind == "project" then
			hl = "RovueProject"
		elseif node.kind == "root" then
			hl = "RovueRoot"
		elseif node.class == "Script" or node.class == "LocalScript" or node.class == "ModuleScript" then
			hl = "RovueScript"
		end
		local name_start = text:find(node.display or node.name or "", 1, true)
		if name_start then
			name_start = name_start - 1
			api.nvim_buf_set_extmark(state.buf, ns, index - 1, name_start, {
				end_col = name_start + #(node.display or node.name or ""),
				hl_group = hl,
			})
		end
		local hint = hints[index]
		if hint then
			local hint_start = text:find(hint, 1, true)
			if hint_start then
				api.nvim_buf_set_extmark(state.buf, ns, index - 1, hint_start - 1, {
					end_col = hint_start - 1 + #hint,
					hl_group = "RovueHint",
				})
			end
		end
		if config.options.explorer.show_class and node.class ~= "" then
			api.nvim_buf_set_extmark(state.buf, ns, index - 1, 0, {
				virt_text = { { node.class, "RovueClass" } },
				virt_text_pos = "eol",
			})
		end
	end

	local line = 1
	if state.current and state.node_to_line[state.current.path] then
		line = state.node_to_line[state.current.path]
	elseif #lines > 0 then
		state.current = state.line_to_node[1]
	end
	if state.current and state.current.project then
		state.project = state.current.project
	end
	if state.win and api.nvim_win_is_valid(state.win) then
		pcall(api.nvim_win_set_cursor, state.win, { line, 0 })
	end
end

function M.select(node)
	if node == nil or node.kind == "workspace" then
		return
	end
	if node.project then
		state.project = node.project
	end
	state.current = node
	if state.win and api.nvim_win_is_valid(state.win) then
		local line = state.node_to_line[node.path]
		if line then
			pcall(api.nvim_win_set_cursor, state.win, { line, 0 })
		end
	end
end

local function map(mode, lhs, rhs, desc)
	vim.keymap.set(mode, lhs, rhs, {
		buffer = state.buf,
		silent = true,
		nowait = #lhs == 1,
		desc = "Rovue: " .. (desc or lhs),
	})
end

local function visual_action(action)
	local first = vim.fn.line("'<")
	local last = vim.fn.line("'>")
	if first == 0 or last == 0 then
		first = vim.fn.line("v")
		last = first
	end
	local nodes = M.nodes_in_range(first, last)
	vim.cmd("normal! \27")
	if action == "delete" then
		actions.delete(nodes)
	elseif action == "move" then
		actions.move(nodes)
	elseif action == "copy" then
		actions.copy(nodes)
	elseif action == "cut" then
		actions.cut(nodes)
	elseif action == "model" then
		actions.group("Model", nodes)
	elseif action == "folder" then
		actions.group("Folder", nodes)
	end
end

function M.setup_mappings()
	local function move_next()
		M.move_next()
	end
	map("n", "j", move_next, "next sibling")
	map("n", "<Down>", move_next, "next sibling")
	map("n", "k", function()
		M.move_prev()
	end, "previous sibling")
	map("n", "<Up>", function()
		M.move_prev()
	end, "previous sibling")
	map("n", "h", function()
		M.move_leave()
	end, "parent / collapse")
	map("n", "<Left>", function()
		M.move_leave()
	end, "parent / collapse")
	map("n", "l", function()
		M.move_enter()
	end, "child / open")
	map("n", "<Right>", function()
		M.move_enter()
	end, "child / open")
	map("n", "<CR>", function()
		M.activate()
	end, "open instance")
	map("n", "o", function()
		M.toggle_expand()
	end, "toggle expand")
	map("n", "gg", function()
		M.first()
	end, "first sibling")
	map("n", "G", function()
		M.last()
	end, "last sibling")
	map("n", "<C-d>", function()
		M.move_by(5)
	end, "down five")
	map("n", "<C-u>", function()
		M.move_by(-5)
	end, "up five")
	map("n", "a", function()
		actions.create()
	end, "create instance")
	map("n", "i", function()
		actions.insert_model()
	end, "insert model")
	map("n", "r", function()
		actions.rename()
	end, "rename")
	map("n", "d", function()
		actions.delete()
	end, "delete")
	map("n", "c", function()
		actions.duplicate()
	end, "duplicate")
	map("n", "m", function()
		actions.move()
	end, "move")
	map("n", "x", function()
		actions.cut()
	end, "cut")
	map("n", "y", function()
		actions.copy()
	end, "copy")
	map("n", "p", function()
		actions.paste()
	end, "paste")
	map("n", "P", function()
		actions.paste_pick()
	end, "paste into")
	map("n", "gm", function()
		actions.group("Model")
	end, "group as Model")
	map("n", "gf", function()
		actions.group("Folder")
	end, "group as Folder")
	map("n", "u", function()
		actions.ungroup()
	end, "ungroup")
	map("n", "e", function()
		actions.export_menu()
	end, "export")
	map("n", "gy", function()
		actions.copy_path(nil, false)
	end, "copy relative path")
	map("n", "gY", function()
		actions.copy_path(nil, true)
	end, "copy absolute path")
	map("n", "K", function()
		actions.details()
	end, "details")
	map("n", "/", function()
		M.filter_prompt()
	end, "filter")
	map("n", "f", function()
		M.toggle_flat()
	end, "flat mode")
	map("n", "F", function()
		M.toggle_follow()
	end, "follow")
	map("n", "R", function()
		M.reload()
	end, "refresh")
	map("n", "zp", function()
		M.select_parent()
	end, "select parent")
	map("n", "zc", function()
		M.select_children()
	end, "select children")
	map("n", "zR", function()
		M.expand_all()
	end, "expand all")
	map("n", "zM", function()
		M.collapse_all()
	end, "collapse all")
	map("n", "q", function()
		M.close()
	end, "close")
	map("n", "<Esc>", function()
		if state.filter ~= "" then
			state.filter = ""
			M.render()
		else
			M.close()
		end
	end, "close or clear filter")
	map("n", "?", function()
		M.help()
	end, "help")

	map("x", "d", function()
		visual_action("delete")
	end, "delete selection")
	map("x", "m", function()
		visual_action("move")
	end, "move selection")
	map("x", "y", function()
		visual_action("copy")
	end, "copy selection")
	map("x", "x", function()
		visual_action("cut")
	end, "cut selection")
	map("x", "gm", function()
		visual_action("model")
	end, "group selection as Model")
	map("x", "gf", function()
		visual_action("folder")
	end, "group selection as Folder")
end

local function open_window()
	local width = config.options.explorer.width or 40
	if config.options.explorer.layout == "float" then
		local height = math.max(8, math.min(30, vim.o.lines - 6))
		return api.nvim_open_win(state.buf, true, {
			relative = "editor",
			width = width,
			height = height,
			row = 2,
			col = 2,
			border = "rounded",
			title = " Rovue ",
			title_pos = "left",
		})
	end
	vim.cmd("topleft " .. width .. "vsplit")
	local win = api.nvim_get_current_win()
	api.nvim_win_set_buf(win, state.buf)
	return win
end

local function build_root(projects, workspace_dir)
	state.projects = projects
	state.workspace_dir = workspace_dir
	state.project = projects[1]
	if #projects == 1 then
		return tree.project_node(projects[1])
	end
	return tree.workspace_node(projects, workspace_dir)
end

local function show(projects, workspace_dir, origin, opts)
	if projects == nil or #projects == 0 then
		util.notify("Rovue: no rovue.yaml found. Run :Rovue init first.", vim.log.levels.WARN)
		return
	end

	if origin == nil or not api.nvim_win_is_valid(origin) then
		origin = api.nvim_get_current_win()
	end
	state.prev_win = origin
	state.origin_buf = api.nvim_win_get_buf(origin)
	state.follow = opts.follow ~= nil and opts.follow or config.options.explorer.follow

	if state.buf == nil or not api.nvim_buf_is_valid(state.buf) then
		state.buf = api.nvim_create_buf(false, true)
		vim.bo[state.buf].buftype = "nofile"
		vim.bo[state.buf].bufhidden = "hide"
		vim.bo[state.buf].swapfile = false
		vim.bo[state.buf].filetype = "rovue"
	end

	state.win = open_window()
	vim.wo[state.win].number = false
	vim.wo[state.win].relativenumber = false
	vim.wo[state.win].signcolumn = "no"
	vim.wo[state.win].foldcolumn = "0"
	vim.wo[state.win].wrap = false
	vim.wo[state.win].cursorline = true
	vim.wo[state.win].winfixwidth = true

	state.project_node = build_root(projects, workspace_dir)
	state.all = nil
	state.filter = ""
	state.flat = config.options.explorer.flat_by_default
	state.current = #projects == 1 and state.project_node or state.project_node.children[1]

	M.setup_mappings()
	tree.load_orders(function()
		if is_open() then
			tree.resort(state.project_node)
			M.render()
		end
	end, state.project.dir)
	M.render()

	if opts.focus == false then
		if state.prev_win and api.nvim_win_is_valid(state.prev_win) then
			state.suppress_leave = true
			api.nvim_set_current_win(state.prev_win)
			state.suppress_leave = false
		end
	end

	if state.follow or opts.reveal then
		M.reveal_current()
	end
end

function M.open(opts)
	opts = opts or {}
	if is_open() then
		api.nvim_set_current_win(state.win)
		M.render()
		return
	end

	local origin = api.nvim_get_current_win()
	if opts.projects then
		project.load_many(opts.projects, function(loaded)
			show(loaded, opts.workspace_dir or vim.fn.getcwd(), origin, opts)
		end)
		return
	end

	local roots, workspace_dir = project.resolve(0)
	if roots == nil or #roots == 0 then
		util.notify("Rovue: no rovue.yaml found. Run :Rovue init first.", vim.log.levels.WARN)
		return
	end
	project.load_many(roots, function(loaded)
		show(loaded, opts.workspace_dir or workspace_dir, origin, opts)
	end)
end

function M.close()
	if not is_open() or state.closing then
		return
	end
	state.closing = true
	local previous = state.prev_win
	local focused = api.nvim_get_current_win() == state.win
	pcall(api.nvim_win_close, state.win, true)
	state.win = nil
	-- Only restore the origin when we are closing the focused panel. When the
	-- panel collapses because focus moved elsewhere, stealing focus back would
	-- fight the user's window command.
	if focused and previous and api.nvim_win_is_valid(previous) and api.nvim_get_current_win() ~= previous then
		api.nvim_set_current_win(previous)
	end
	state.closing = false
end

--- One key, three states: open and focus, focus an already visible panel, or
--- collapse it back to the editor.
function M.toggle()
	if is_open() then
		if api.nvim_get_current_win() == state.win then
			M.close()
		else
			M.focus()
		end
	else
		M.open()
	end
end

function M.focus()
	if is_open() then
		api.nvim_set_current_win(state.win)
	else
		M.open()
	end
end

function M.refresh()
	local projects = active_projects()
	if #projects == 0 then
		return
	end
	for _, loaded in ipairs(projects) do
		tree.invalidate(loaded)
	end
	state.all = nil
	if #projects == 1 then
		state.project = projects[1]
		state.project_node = tree.project_node(projects[1])
		state.current = state.project_node
	else
		state.project_node = tree.workspace_node(projects, state.workspace_dir)
		state.current = state.project_node.children[1]
	end
	M.render()
end

function M.reload()
	local projects = active_projects()
	if #projects == 0 then
		return
	end
	-- Re-run discovery so a new or removed child project is reflected too.
	local roots = #projects > 1 and project.discover(state.workspace_dir or vim.fn.getcwd()) or nil
	if roots == nil or #roots == 0 then
		roots = {}
		for _, loaded in ipairs(projects) do
			table.insert(roots, loaded.dir)
		end
	end
	for _, root in ipairs(roots) do
		project.invalidate(root)
	end
	project.load_many(roots, function(loaded)
		if #loaded == 0 or not is_open() then
			return
		end
		state.projects = loaded
		state.project = loaded[1]
		for _, item in ipairs(loaded) do
			tree.invalidate(item)
		end
		state.all = nil
		state.project_node = #loaded == 1 and tree.project_node(loaded[1])
			or tree.workspace_node(loaded, state.workspace_dir)
		state.current = #loaded == 1 and state.project_node or state.project_node.children[1]
		M.render()
	end)
end

local function select_path(path)
	local node = tree.find_by_path(state.project_node, path)
	if node == nil then
		node = tree.instance_for_path(state.project_node, path)
	end
	if node == nil then
		return false
	end
	tree.expand_ancestors(node)
	state.current = node
	if node.project then
		state.project = node.project
	end
	M.render()
	return true
end

function M.reveal(path)
	if path == nil or path == "" then
		return
	end
	local projects = active_projects()
	if #projects == 0 then
		return
	end
	if #projects == 1 then
		ensure_all(function()
			select_path(path)
		end)
		return
	end
	local loaded = project_for_path(path)
	if loaded == nil then
		return
	end
	-- Load only the project that owns the buffer, not every project in the
	-- workspace. This keeps `follow` cheap on large multi-root workspaces.
	tree.load_all(loaded, function(project_node)
		graft(project_node)
		select_path(path)
	end)
end

function M.reveal_current()
	local name = nil
	if state.origin_buf and api.nvim_buf_is_valid(state.origin_buf) then
		name = api.nvim_buf_get_name(state.origin_buf)
	end
	if name == nil or name == "" then
		name = api.nvim_buf_get_name(0)
	end
	if name == "" or name == nil then
		return
	end
	M.reveal(name)
end

local function entry_index()
	if state.current == nil then
		return nil, #state.line_to_node
	end
	for index, node in ipairs(state.line_to_node) do
		if node == state.current then
			return index, #state.line_to_node
		end
	end
	return nil, #state.line_to_node
end

--- Visible children: a project promotes its technical roots; a workspace
--- exposes its project folders.
local function children_of(node)
	if node == nil then
		return {}
	end
	if node.kind == "project" then
		return movement.promoted(node)
	end
	return node.children or {}
end

function M.move_next()
	if state.filter ~= "" or state.flat or config.options.explorer.movement == "visible" then
		local index, count = entry_index()
		if count == 0 then
			return
		end
		local next_index = (index or 0) + 1
		if next_index > count then
			next_index = config.options.explorer.wrap and 1 or count
		end
		M.select(state.line_to_node[next_index])
		return
	end

	if state.current and state.current.kind == "workspace" then
		local first = children_of(state.current)[1]
		if first then
			M.select(first)
		end
		return
	end
	if state.current and state.current.kind == "project" then
		local first = children_of(state.current)[1]
		if first then
			M.select(first)
		end
		return
	end
	local next_node = movement.next(state.current, config.options.explorer.wrap)
	if next_node then
		M.select(next_node)
	end
end

function M.move_prev()
	if state.filter ~= "" or state.flat or config.options.explorer.movement == "visible" then
		local index, count = entry_index()
		if count == 0 then
			return
		end
		local prev_index = (index or count + 1) - 1
		if prev_index < 1 then
			prev_index = config.options.explorer.wrap and count or 1
		end
		M.select(state.line_to_node[prev_index])
		return
	end

	local prev_node = movement.prev(state.current, config.options.explorer.wrap)
	if prev_node then
		M.select(prev_node)
	end
end

function M.move_by(amount)
	local index, count = entry_index()
	if count == 0 then
		return
	end
	local target = math.max(1, math.min(count, (index or 1) + amount))
	M.select(state.line_to_node[target])
end

function M.first()
	if state.filter ~= "" or state.flat or config.options.explorer.movement == "visible" then
		if state.line_to_node[1] then
			M.select(state.line_to_node[1])
		end
		return
	end
	if state.current and state.current.kind == "project" then
		local first = children_of(state.current)[1]
		if first then
			M.select(first)
		end
		return
	end
	local first = movement.first(state.current)
	if first then
		M.select(first)
	end
end

function M.last()
	if state.filter ~= "" or state.flat or config.options.explorer.movement == "visible" then
		if state.line_to_node[#state.line_to_node] then
			M.select(state.line_to_node[#state.line_to_node])
		end
		return
	end
	if state.current and state.current.kind == "project" then
		local children = children_of(state.current)
		local last = children[#children]
		if last then
			M.select(last)
		end
		return
	end
	local last = movement.last(state.current)
	if last then
		M.select(last)
	end
end

function M.move_enter()
	local node = state.current
	if node == nil then
		return
	end
	if node.kind == "workspace" or node.kind == "project" then
		local first = children_of(node)[1]
		if first then
			if node.kind == "workspace" then
				M.select(first)
			else
				node.expanded = true
				M.render()
				M.select(first)
			end
		end
		return
	end

	if node.has_init and node.kind == "instance" and node.children == nil then
		M.open_current()
		return
	end

	if node.children == nil then
		tree.load(node, function()
			node.expanded = true
			M.render()
			if node.children and node.children[1] then
				M.select(node.children[1])
			else
				M.open_current()
			end
		end)
		return
	end

	if #node.children == 0 then
		M.open_current()
		return
	end

	if not node.expanded then
		node.expanded = true
		M.render()
	else
		M.select(node.children[1])
	end
end

function M.move_leave()
	local node = state.current
	if node == nil then
		return
	end
	if node.expanded and node.kind ~= "workspace" then
		node.expanded = false
		M.render()
		return
	end
	if node.parent then
		local parent = node.parent
		if parent.hidden then
			parent = parent.parent
		end
		if parent then
			M.select(parent)
		end
	end
end

function M.toggle_expand()
	local node = state.current
	if node == nil then
		return
	end
	if node.children == nil then
		tree.load(node, function()
			node.expanded = true
			M.render()
		end)
		return
	end
	node.expanded = not node.expanded
	M.render()
end

function M.activate()
	local node = state.current
	if node == nil then
		return
	end
	if node.kind == "project" or node.kind == "workspace" or node.kind == "root" then
		M.toggle_expand()
		return
	end
	M.open_current()
end

function M.open_current()
	local node = state.current
	if node == nil then
		return
	end
	local target = components.primary(node)
	if target == nil then
		util.notify(("Rovue: %s has no init.luau or meta.yaml."):format(node.display or node.name), vim.log.levels.WARN)
		return
	end
	M.open_file(target)
end

function M.open_file(path)
	if path == nil then
		return
	end
	if config.options.explorer.close_on_open then
		M.close()
	end
	local target = state.prev_win
	if target == nil or not api.nvim_win_is_valid(target) or target == state.win then
		target = nil
		for _, win in ipairs(api.nvim_list_wins()) do
			if win ~= state.win then
				target = win
				break
			end
		end
	end
	if target == nil then
		M.close()
		vim.cmd("edit " .. vim.fn.fnameescape(path))
		return
	end
	api.nvim_set_current_win(target)
	vim.cmd("edit " .. vim.fn.fnameescape(path))
end

function M.filter_prompt()
	vim.ui.input({ prompt = "Rovue filter: ", default = state.filter }, function(input)
		state.filter = util.trim(input or "")
		if state.filter ~= "" then
			ensure_all(function()
				M.render()
			end)
		else
			M.render()
		end
	end)
end

function M.toggle_flat()
	if state.flat then
		state.flat = false
		M.render()
		return
	end
	ensure_all(function()
		state.flat = true
		M.render()
	end)
end

function M.toggle_follow()
	state.follow = not state.follow
	util.notify(("Rovue follow %s."):format(state.follow and "enabled" or "disabled"))
end

function M.select_parent()
	local node = state.current
	if node and node.parent then
		local parent = node.parent
		if parent.hidden then
			parent = parent.parent
		end
		M.select(parent)
	end
end

local function first_child(node)
	return children_of(node)[1]
end

function M.select_children()
	local node = state.current
	if node == nil then
		return
	end
	if node.children == nil then
		tree.load(node, function()
			node.expanded = true
			M.render()
			local child = first_child(node)
			if child then
				M.select(child)
			end
		end)
		return
	end
	local child = first_child(node)
	if child then
		node.expanded = true
		M.render()
		M.select(child)
	end
end

local function set_expanded(node, value)
	if not node.hidden then
		node.expanded = value
	end
	for _, child in ipairs(node.children or {}) do
		set_expanded(child, value)
	end
end

function M.expand_all()
	ensure_all(function()
		set_expanded(state.project_node, true)
		M.render()
	end)
end

function M.collapse_all()
	if state.project_node then
		set_expanded(state.project_node, false)
		state.project_node.expanded = true
	end
	M.render()
end

function M.help()
	local lines = {
		"Rovue explorer",
		"",
		"Movement",
		"  j / <Down>    next sibling",
		"  k / <Up>      previous sibling",
		"  h / <Left>    collapse, then parent",
		"  l / <Right>   expand, then first child (or open a script)",
		"  <CR>          open init.luau or meta.yaml",
		"  o             toggle expand",
		"  gg / G        first / last sibling",
		"  <C-d> / <C-u> five down / up",
		"",
		"Instances",
		"  a  create      i  insert model",
		"  r  rename      d  delete",
		"  c  duplicate   m  move",
		"  x  cut         y  copy       p  paste",
		"  gm / gf        group as Model / Folder",
		"  u  ungroup     e  export",
		"",
		"View",
		"  /  filter      f  flat mode",
		"  F  follow      R  refresh",
		"  q / <Esc>      close",
	}
	local buf = api.nvim_create_buf(false, true)
	api.nvim_buf_set_lines(buf, 0, -1, false, lines)
	vim.bo[buf].modifiable = false
	vim.bo[buf].bufhidden = "wipe"
	local width = 58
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
	vim.keymap.set("n", "q", function()
		api.nvim_win_close(win, true)
	end, { buffer = buf, silent = true })
	vim.keymap.set("n", "<Esc>", function()
		api.nvim_win_close(win, true)
	end, { buffer = buf, silent = true })
end

function M.setup_autocmds()
	local group = api.nvim_create_augroup("RovueExplorer", { clear = true })

	api.nvim_create_autocmd({ "BufEnter", "BufWinEnter" }, {
		group = group,
		callback = function(args)
			components.setup_buffer(args.buf)
			if is_open() and state.follow and args.buf ~= state.buf then
				local name = api.nvim_buf_get_name(args.buf)
				if name ~= "" then
					local timer = (vim.uv or vim.loop).new_timer()
					timer:start(80, 0, function()
						timer:stop()
						timer:close()
						vim.schedule(function()
							if is_open() and state.follow then
								M.reveal(name)
							end
						end)
					end)
				end
			end
		end,
	})

	api.nvim_create_autocmd("WinEnter", {
		group = group,
		callback = function()
			if state.suppress_leave or state.closing or not is_open() then
				return
			end
			if not config.options.explorer.close_on_leave then
				return
			end
			local current = api.nvim_get_current_win()
			if current == state.win then
				return
			end
			-- Floating windows belong to pickers, prompts and terminals. Closing
			-- the explorer for those would pull the tree out from under an action.
			local ok, window = pcall(api.nvim_win_get_config, current)
			if ok and window and window.relative ~= "" then
				return
			end
			M.close()
		end,
	})

	local refresh = util.debounce(250, function()
		if state.project then
			M.refresh()
		end
	end)
	api.nvim_create_autocmd("BufWritePost", {
		group = group,
		pattern = { "meta.yaml", "rovue.yaml", "rovue.json", "init.luau", "init.lua" },
		callback = function(args)
			local name = api.nvim_buf_get_name(args.buf)
			if name:match("rovue%.yaml$") or name:match("rovue%.json$") then
				M.reload()
				return
			end
			refresh()
		end,
	})
end

return M
