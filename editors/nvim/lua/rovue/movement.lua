local M = {}

--- The visible top-level children of a project: a hidden root contributes its
--- children directly, matching the VS Code explorer's promoted layout.
function M.promoted(node)
	local result = {}
	for _, child in ipairs(node and node.children or {}) do
		if child.hidden then
			for _, grandchild in ipairs(child.children or {}) do
				table.insert(result, grandchild)
			end
		else
			table.insert(result, child)
		end
	end
	return result
end

--- Siblings are the children of the same visible parent. The project node has
--- its roots as children, so the first `j` from the project header lands on the
--- first visible entry.
function M.siblings(node)
	if node == nil then
		return {}
	end
	local parent = node.parent
	if parent then
		if parent.hidden then
			-- A hidden technical root is promoted into its parent. A hidden
			-- workspace is the top level, so its children are the siblings.
			if parent.parent then
				return M.promoted(parent.parent)
			end
			return M.promoted(parent)
		end
		if parent.kind == "project" then
			return M.promoted(parent)
		end
		return parent.children or {}
	end
	return { node }
end

function M.index(node)
	local list = M.siblings(node)
	for index, candidate in ipairs(list) do
		if candidate == node then
			return index, list
		end
	end
	return nil, list
end

function M.next(node, wrap)
	if node == nil then
		return nil
	end
	local index, list = M.index(node)
	if index == nil then
		return list[1]
	end
	if index < #list then
		return list[index + 1]
	end
	if wrap then
		return list[1]
	end
	return nil
end

function M.prev(node, wrap)
	if node == nil then
		return nil
	end
	local index, list = M.index(node)
	if index == nil then
		return list[#list]
	end
	if index > 1 then
		return list[index - 1]
	end
	if wrap then
		return list[#list]
	end
	return nil
end

function M.first(node)
	local _, list = M.index(node)
	return list[1]
end

function M.last(node)
	local _, list = M.index(node)
	return list[#list]
end

--- Flatten the visible tree. Children are only walked when the node is
--- expanded, so this is exactly what the explorer renders.
function M.visible(roots)
	local result = {}
	local function walk(node)
		if node.hidden then
			for _, child in ipairs(node.children or {}) do
				walk(child)
			end
			return
		end
		table.insert(result, node)
		if node.expanded and node.children then
			for _, child in ipairs(node.children) do
				walk(child)
			end
		end
	end
	for _, root in ipairs(roots or {}) do
		walk(root)
	end
	return result
end

local function visible_index(node, roots)
	local list = M.visible(roots)
	for index, candidate in ipairs(list) do
		if candidate == node then
			return index, list
		end
	end
	return nil, list
end

function M.next_visible(node, roots, wrap)
	local index, list = visible_index(node, roots)
	if index == nil then
		return list[1]
	end
	if index < #list then
		return list[index + 1]
	end
	if wrap then
		return list[1]
	end
	return nil
end

function M.prev_visible(node, roots, wrap)
	local index, list = visible_index(node, roots)
	if index == nil then
		return list[#list]
	end
	if index > 1 then
		return list[index - 1]
	end
	if wrap then
		return list[#list]
	end
	return nil
end

function M.first_visible(roots)
	return M.visible(roots)[1]
end

function M.last_visible(roots)
	local list = M.visible(roots)
	return list[#list]
end

function M.depth(node)
	local depth = 0
	local parent = node and node.parent
	while parent do
		depth = depth + 1
		parent = parent.parent
	end
	return depth
end

return M
