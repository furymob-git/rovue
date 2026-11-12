local M = {}

--- Defaults. Every key can be overridden by `require('rovue').setup({ ... })`.
M.defaults = {
	executable = nil,

	-- Activate the plugin as soon as a Rovue project is detected, like the VS
	-- Code extension's `workspaceContains:**/rovue.yaml` trigger. Activation
	-- installs the global keymaps and filetype support.
	auto_activate = true,

	-- Open the explorer when Neovim starts on an empty buffer. Starting with a
	-- file keeps the editor focused; the explorer is one key away.
	auto_open = true,

	keymaps = {
		enabled = true,
		toggle_explorer = "<leader>re",
		focus_explorer = "<leader>rE",
		find_instance = "<leader>rf",
		next_instance = "]r",
		prev_instance = "[r",
		cycle_component = "<leader>rc",
		open_init = "<leader>ri",
		open_meta = "<leader>rm",
		build = "<leader>rb",
		check = "<leader>rd",
		push = "<leader>rp",
		pull = "<leader>rP",
		server_menu = "<leader>rs",
		sourcemap = "<leader>rg",
		help = "<leader>r?",
	},

	explorer = {
		layout = "sidebar", -- "sidebar" | "float"
		width = 40,
		-- "siblings": j/k stay on one level, h/l walk the tree.
		-- "visible":  j/k walk every expanded line, like a regular Vim tree.
		movement = "siblings",
		follow = true,
		show_class = true,
		show_storage_hint = true,
		flat_by_default = false,
		wrap = false,
		-- An explorer focused with <leader>re is a modal panel: moving to the
		-- editor collapses it again, so the layout never competes with a real
		-- split. Set this to false for a persistent NERDTree-style sidebar.
		close_on_open = true,
		close_on_leave = true,
	},

	project = {
		-- `rovue.yaml` may sit in the working directory or in a descendant.
		-- Discovery is git-style: once a project is found its subdirectories
		-- are not scanned further. 0 means only the working directory itself.
		discovery_depth = 2,
		-- Directory names that are never part of project discovery.
		discovery_ignored = {
			".git",
			".hg",
			".svn",
			".vscode",
			".freebuff",
			".gemini",
			"node_modules",
			"target",
			"dist",
			"build",
			"bin",
			"vendor",
			"obj",
			"Library",
			"Temp",
			"Logs",
		},
		-- Safety valve for very large trees. Discovery stops after visiting
		-- this many directories.
		discovery_limit = 1024,
	},

	components = {
		cycle = "<Tab>",
		reverse = "<S-Tab>",
	},

	diagnostics = {
		enabled = true,
		on_save = true,
		debounce = 300,
	},
}

M.options = vim.deepcopy(M.defaults)

--- True once setup() has run, including when a caller configures the module
--- directly. Auto-activation uses this to avoid overwriting explicit options
--- with defaults.
M.configured = false

local is_list = vim.islist or vim.tbl_islist

local function merge(base, override)
	local result = vim.deepcopy(base)
	for key, value in pairs(override or {}) do
		if type(value) == "table" and type(result[key]) == "table" and not is_list(value) then
			result[key] = merge(result[key], value)
		else
			result[key] = value
		end
	end
	return result
end

function M.setup(opts)
	M.options = merge(M.defaults, opts or {})
	M.configured = true
	return M.options
end

return M
