if vim.g.loaded_rovue == 1 then
	return
end
vim.g.loaded_rovue = 1

vim.api.nvim_create_user_command("Rovue", function(opts)
	require("rovue").command(opts)
end, {
	nargs = "*",
	desc = "Rovue project commands",
	complete = function(arglead, cmdline, cursorpos)
		return require("rovue").complete(arglead, cmdline, cursorpos)
	end,
})

--- Activation is deliberately dormant outside a project. It mirrors the VS
--- Code extension's `workspaceContains:**/rovue.yaml` trigger instead of
--- installing `<leader>r*` mappings in every Neovim session.
local function activate()
	pcall(function()
		require("rovue").maybe_activate()
	end)
end

vim.api.nvim_create_autocmd("VimEnter", {
	once = true,
	callback = function()
		-- Let plugin managers and dashboards finish their own startup work.
		vim.schedule(activate)
	end,
})

-- A lazily loaded plugin misses VimEnter; activate as soon as it is sourced.
if vim.v.vim_did_enter == 1 then
	vim.schedule(activate)
end

-- Opening a Rovue file from an unrelated session (for example `:e
-- ~/game/src/Foo/init.luau`) activates the plugin for that buffer without
-- opening the explorer and stealing focus.
vim.api.nvim_create_autocmd("BufReadPost", {
	pattern = { "rovue.yaml", "rovue.json", "meta.yaml", "init.luau", "init.lua" },
	callback = function(args)
		if vim.g.rovue_active == 1 then
			return
		end
		if vim.api.nvim_buf_get_name(args.buf) ~= "" then
			vim.schedule(activate)
		end
	end,
})

-- `:cd` into a project installs the keymaps too, but never opens the panel:
-- the user asked to change directory, not to change window layout.
vim.api.nvim_create_autocmd("DirChanged", {
	callback = function()
		if vim.g.rovue_active == 1 then
			return
		end
		vim.schedule(function()
			pcall(function()
				require("rovue").maybe_activate({ open = false })
			end)
		end)
	end,
})
