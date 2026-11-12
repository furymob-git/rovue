local modules = {
	"rovue",
	"rovue.version",
	"rovue.config",
	"rovue.util",
	"rovue.cli",
	"rovue.project",
	"rovue.tree",
	"rovue.movement",
	"rovue.components",
	"rovue.actions",
	"rovue.explorer",
	"rovue.diagnostics",
	"rovue.server",
	"rovue.statusline",
	"rovue.health",
}

return function(T)
	T.test("every module loads", function()
		for _, name in ipairs(modules) do
			local ok, value = pcall(require, name)
			T.truthy(ok, ("could not require %s: %s"):format(name, tostring(value)))
			T.truthy(type(value) == "table", name .. " did not return a table")
		end
	end)
end
