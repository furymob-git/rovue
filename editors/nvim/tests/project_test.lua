local project = require("rovue.project")
local util = require("rovue.util")

local function workspace(files)
	local root = vim.fn.tempname()
	vim.fn.mkdir(root, "p")
	for _, relative in ipairs(files) do
		local path = util.join(root, relative)
		vim.fn.mkdir(util.dirname(path), "p")
		vim.fn.writefile({ "root: src" }, path)
	end
	return root
end

return function(T)
	T.test("discovery returns the workspace root itself", function()
		local root = workspace({ "rovue.yaml" })
		T.eq(project.discover(root), { util.normalize(root) })
		vim.fn.delete(root, "rf")
	end)

	T.test("discovery finds direct child projects", function()
		local root = workspace({ "one/rovue.yaml", "two/rovue.yaml" })
		local found = project.discover(root)
		T.eq(#found, 2)
		T.eq(util.basename(found[1]), "one")
		T.eq(util.basename(found[2]), "two")
		vim.fn.delete(root, "rf")
	end)

	T.test("discovery stops below a project", function()
		local root = workspace({ "one/rovue.yaml", "one/nested/rovue.yaml" })
		local found = project.discover(root)
		T.eq(#found, 1)
		T.eq(util.basename(found[1]), "one")
		vim.fn.delete(root, "rf")
	end)

	T.test("discovery ignores build and hidden directories", function()
		local root = workspace({
			"node_modules/dependency/rovue.yaml",
			".cache/hidden/rovue.yaml",
			"target/build/rovue.yaml",
			"game/rovue.yaml",
		})
		local found = project.discover(root)
		T.eq(#found, 1)
		T.eq(util.basename(found[1]), "game")
		vim.fn.delete(root, "rf")
	end)

	T.test("discovery honours its depth limit", function()
		local root = workspace({ "one/two/rovue.yaml" })
		T.eq(#project.discover(root, { depth = 1 }), 0)
		T.eq(#project.discover(root, { depth = 2 }), 1)
		vim.fn.delete(root, "rf")
	end)
end
