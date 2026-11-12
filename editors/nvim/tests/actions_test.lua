local actions = require("rovue.actions")

return function(T)
	T.test("container_path puts scripts beside, not inside, their children", function()
		local project = { kind = "project", path = "/p", children = {} }
		local folder = {
			kind = "instance",
			path = "/p/Foo",
			class = "Folder",
			has_meta = true,
			parent = project,
			children = {},
		}
		local script = {
			kind = "instance",
			path = "/p/Foo/Script",
			class = "Script",
			has_meta = true,
			has_init = true,
			parent = folder,
			children = {},
		}
		project.children = { folder }
		folder.children = { script }

		T.eq(actions.container_path(folder), folder.path)
		T.eq(actions.container_path(script), folder.path)
		T.eq(actions.container_path(project), folder.path)
		T.eq(actions.container_path({ kind = "instance", path = "/p/Bare", parent = folder }), folder.path)
	end)

	T.test("a hidden root is still the project container", function()
		local project = { kind = "project", path = "/p", children = {} }
		local hidden = { kind = "root", path = "/p/src", hidden = true, parent = project, children = {} }
		project.children = { hidden }
		T.eq(actions.container_path(project), hidden.path)
	end)
end
