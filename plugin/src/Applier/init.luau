--!strict
local CollectionService = game:GetService("CollectionService")

local Applier = {}
Applier.OnLocalMutation = Instance.new("BindableEvent")

local isMuted = false

function Applier.handlePayload(payload: any)
	if not payload or not payload.action or not payload.data then
		return
	end

	isMuted = true

	local action = payload.action
	local data = payload.data

	if action == "CREATE_INSTANCE" or action == "UPDATE_PROPERTY" then
		local pathStr = data.path
		local className = data.ClassName or "Folder"
		local properties = data.Properties or {}
		local attributes = data.Attributes or {}
		local tags = data.Tags or {}

		local instance = Applier.getOrCreatePath(pathStr, className)
		if instance then
			for k, v in pairs(properties) do
				pcall(function()
					(instance :: any)[k] = v
				end)
			end

			for ak, av in pairs(attributes) do
				pcall(function()
					instance:SetAttribute(ak, av)
				end)
			end

			for _, tag in ipairs(tags) do
				pcall(function()
					CollectionService:AddTag(instance, tag)
				end)
			end
		end
	elseif action == "UPDATE_SCRIPT" then
		local pathStr = data.path
		local content = data.content
		local instance = Applier.resolvePath(pathStr)
		if instance and instance:IsA("LuaSourceContainer") then
			(instance :: any).Source = content
		end
	elseif action == "REMOVE_INSTANCE" then
		local pathStr = data.path
		local instance = Applier.resolvePath(pathStr)
		if instance then
			instance:Destroy()
		end
	end

	task.defer(function()
		isMuted = false
	end)
end

function Applier.resolvePath(pathStr: string): Instance?
	if not pathStr or pathStr == "" then
		return nil
	end
	local parts = string.split(pathStr, "/")
	local current: Instance? = game

	for _, part in ipairs(parts) do
		if part == "" or part == "." then
			continue
		end
		if current then
			current = current:FindFirstChild(part)
		end
	end
	return current
end

function Applier.getOrCreatePath(pathStr: string, className: string): Instance?
	local parts = string.split(pathStr, "/")
	local current: Instance = game

	for i, part in ipairs(parts) do
		if part == "" or part == "." then
			continue
		end
		local child = current:FindFirstChild(part)
		if not child then
			if i == #parts then
				child = Instance.new(className)
				child.Name = part
				child.Parent = current
			else
				child = Instance.new("Folder")
				child.Name = part
				child.Parent = current
			end
		end
		current = child
	end

	return current
end

return Applier
