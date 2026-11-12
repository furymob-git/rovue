local source = debug.getinfo(1, "S").source
if source:sub(1, 1) == "@" then
	source = source:sub(2)
end
local tests_dir = vim.fs.dirname(source)
local plugin_dir = vim.fs.dirname(tests_dir)

vim.opt.rtp:prepend(plugin_dir)
vim.opt.rtp:prepend(tests_dir)
package.path = tests_dir .. "/?.lua;" .. package.path
vim.opt.swapfile = false
vim.opt.shadafile = "NONE"
