local tree = require("rovue.tree")
local util = require("rovue.util")

return function(T)
	T.test("sort follows Studio order then display name", function()
		local nodes = {
			{ display = "b", name = "b", class = "Folder" },
			{ display = "a", name = "a", class = "Part" },
			{ display = "A", name = "A", class = "Folder" },
		}
		tree.sort(nodes, { Part = 10, Folder = 20 })
		T.eq(nodes[1].class, "Part")
		T.eq(nodes[2].display, "A")
		T.eq(nodes[3].display, "b")
	end)

	T.test("resort walks children after orders load", function()
		local project = { path = "/p", kind = "project", children = {} }
		local folder = { display = "b", name = "b", class = "Folder", parent = project, children = {} }
		local script = { display = "a", name = "a", class = "Script", parent = project, children = {} }
		local nested = { display = "z", name = "z", class = "Part", parent = script, children = {} }
		project.children = { script, folder }
		script.children = { nested }
		tree.resort(project, { Folder = 1, Script = 2, Part = 3 })
		T.eq(project.children[1], folder)
		T.eq(project.children[2], script)
	end)

	T.test("instances exclude containers and the project header", function()
		local project = { path = "/p", kind = "project", has_meta = false }
		local folder = { path = "/p/Foo", kind = "instance", has_meta = true }
		local script = { path = "/p/Foo/Bar", kind = "instance", has_init = true }
		local container = { path = "/p/Empty", kind = "instance", has_meta = false, has_init = false }
		local result = tree.instances({ project, folder, script, container })
		T.eq(#result, 2)
		T.eq(result[1], folder)
		T.eq(result[2], script)
	end)

	T.test("the nearest instance owns a component", function()
		local project = { path = "/p", kind = "project", children = {} }
		local foo = { path = "/p/Foo", kind = "instance", has_meta = true, parent = project, children = {} }
		local bar = { path = "/p/Foo/Bar", kind = "instance", has_meta = true, parent = foo, children = {} }
		project.children = { foo }
		foo.children = { bar }

		T.eq(tree.instance_for_path(project, "/p/Foo/Bar/init.luau"), bar)
		T.eq(tree.instance_for_path(project, "/p/Foo/init.luau"), foo)
		T.eq(tree.instance_for_path(project, "/p/Other/init.luau"), nil)
	end)

	T.test("path containment is strict and separator-safe", function()
		T.truthy(tree.is_inside("/p/Foo/Bar/init.luau", "/p/Foo"))
		T.falsy(tree.is_inside("/p/Foobar/init.luau", "/p/Foo"))
		T.falsy(tree.is_inside("/p/Foo", "/p/Foo"))
	end)

	T.test("find_by_path and expand_ancestors", function()
		local project = { path = "/p", kind = "project", expanded = false, children = {} }
		local foo =
			{ path = "/p/Foo", kind = "instance", has_meta = true, parent = project, expanded = false, children = {} }
		local bar =
			{ path = "/p/Foo/Bar", kind = "instance", has_meta = true, parent = foo, expanded = false, children = {} }
		project.children = { foo }
		foo.children = { bar }

		T.eq(tree.find_by_path(project, "/p/Foo/Bar"), bar)
		tree.expand_ancestors(bar)
		T.truthy(foo.expanded)
		T.truthy(project.expanded)
		T.eq(util.basename("/p/Foo/Bar"), "Bar")
	end)

	T.test("a sync root without meta.yaml is hidden", function()
		local project = {
			dir = "/p",
			name = "Demo",
			root = "src",
			roots = {
				{ name = "src", src = "src", path = "/p/src", target = "game", hasMeta = false },
			},
		}
		local node = tree.project_node(project)
		T.eq(#node.children, 1)
		T.truthy(node.children[1].hidden)
		T.truthy(node.children[1].expanded)

		project.roots[1].hasMeta = true
		project.roots[1].className = "Folder"
		node = tree.project_node(project)
		T.falsy(node.children[1].hidden)
	end)

	T.test("a workspace hides itself and promotes its projects", function()
		local one = { dir = "/w/one", name = "One", root = "src", roots = {} }
		local two = { dir = "/w/two", name = "Two", root = "src", roots = {} }
		local node = tree.workspace_node({ one, two }, "/w")
		T.eq(node.kind, "workspace")
		T.truthy(node.hidden)
		T.eq(#node.children, 2)
		T.eq(node.children[1].kind, "project")
		T.eq(node.children[1].parent, node)
		T.eq(node.children[1].display, "One")
		T.eq(node.children[1].rel, "one")
		T.eq(node.children[2].display, "Two")
	end)
end
