local config = require("rovue.config")

local function with_config(options, fn)
	local saved = vim.deepcopy(config.options)
	config.setup(options)
	local ok, err = pcall(fn)
	config.setup(saved)
	if not ok then
		error(err, 0)
	end
end

return function(T)
	T.test("setup merges nested options", function()
		with_config({
			explorer = { width = 55, movement = "visible" },
			keymaps = { toggle_explorer = false },
		}, function()
			T.eq(config.options.explorer.width, 55)
			T.eq(config.options.explorer.movement, "visible")
			T.eq(config.options.explorer.follow, true)
			T.eq(config.options.keymaps.toggle_explorer, false)
		end)
	end)

	T.test("setup does not mutate the defaults", function()
		with_config({ explorer = { width = 12 } }, function()
			T.truthy(config.defaults.explorer.width ~= 12)
		end)
	end)

	T.test("plugin setup preserves options configured before it", function()
		with_config({ executable = "/custom/rovue" }, function()
			T.truthy(config.configured)
			require("rovue").setup()
			T.eq(config.options.executable, "/custom/rovue")
		end)
	end)
end
