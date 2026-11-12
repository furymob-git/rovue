local movement = require("rovue.movement")

return function(T)
	local project = { path = "/p", kind = "project" }
	local a = { path = "/p/a", parent = project, expanded = true }
	local a1 = { path = "/p/a/1", parent = a }
	local a2 = { path = "/p/a/2", parent = a }
	local b = { path = "/p/b", parent = project, expanded = false }
	local b1 = { path = "/p/b/1", parent = b }
	a.children = { a1, a2 }
	b.children = { b1 }
	project.children = { a, b }

	T.test("siblings stay on the same level", function()
		T.eq(movement.next(a), b)
		T.eq(movement.prev(b), a)
		T.eq(movement.next(b), nil)
		T.eq(movement.prev(a), nil)
	end)

	T.test("siblings can wrap", function()
		T.eq(movement.next(b, true), a)
		T.eq(movement.prev(a, true), b)
	end)

	T.test("first and last sibling", function()
		T.eq(movement.first(a1), a1)
		T.eq(movement.last(a1), a2)
	end)

	T.test("visible order walks expanded children", function()
		local nodes = movement.visible(project.children)
		T.eq(#nodes, 4)
		T.eq(nodes[1], a)
		T.eq(nodes[2], a1)
		T.eq(nodes[3], a2)
		T.eq(nodes[4], b)
	end)

	T.test("visible navigation", function()
		T.eq(movement.next_visible(a1, project.children), a2)
		T.eq(movement.next_visible(a2, project.children), b)
		T.eq(movement.next_visible(b, project.children), nil)
		T.eq(movement.prev_visible(a1, project.children), a)
	end)

	T.test("depth counts ancestors", function()
		T.eq(movement.depth(a1), 2)
		T.eq(movement.depth(b), 1)
	end)

	T.test("hidden sync roots promote their children", function()
		local project = { path = "/p", kind = "project", children = {} }
		local hidden = { path = "/p/src", kind = "root", hidden = true, parent = project, children = {} }
		local workspace = { path = "/p/src/Workspace", parent = hidden }
		local players = { path = "/p/src/Players", parent = hidden }
		local shared = { path = "/p/Shared", kind = "root", parent = project, children = {} }
		hidden.children = { workspace, players }
		project.children = { hidden, shared }

		T.eq(movement.next(workspace), players)
		T.eq(movement.next(players), shared)
		T.eq(movement.prev(shared), players)
		T.eq(movement.first(workspace), workspace)
		T.eq(movement.last(workspace), shared)
		T.eq(movement.prev(workspace), nil)

		local visible = movement.visible(project.children)
		T.eq(#visible, 3)
		T.eq(visible[1], workspace)
		T.eq(visible[2], players)
		T.eq(visible[3], shared)
	end)

	T.test("workspace project headers are siblings", function()
		local ws = { path = "/w", kind = "workspace", hidden = true, children = {} }
		local function make(name)
			local project = { path = "/w/" .. name, kind = "project", parent = ws, children = {} }
			local root = { path = "/w/" .. name .. "/src", kind = "root", parent = project, children = {} }
			project.children = { root }
			return project, root
		end
		local one, one_root = make("one")
		local two, two_root = make("two")
		ws.children = { one, two }

		T.eq(movement.siblings(one)[1], one)
		T.eq(movement.siblings(one)[2], two)
		T.eq(movement.next(one), two)
		T.eq(movement.prev(two), one)
		T.eq(movement.next(one_root), nil, "roots stay inside their project")
		T.eq(movement.siblings(one_root)[1], one_root)
		T.eq(movement.depth(two_root), 2)
	end)
end
