--!strict
--[[
	SyncClient
	Full WebSocket Core Sync Engine for Rovue with Trove, Zero-Echo StudioLocks, and DataModel Listeners
--]]

local CollectionService = game:GetService("CollectionService")
local ScriptEditorService = game:GetService("ScriptEditorService")
local RunService = game:GetService("RunService")
local Serializer = require(script.Parent.Serializer)
local Packages = script.Parent.Packages
local Trove = require(Packages.Trove)

local DEFAULT_SERVICES = {
	"Workspace",
	"Players",
	"Lighting",
	"MaterialService",
	"ReplicatedFirst",
	"ReplicatedStorage",
	"ServerScriptService",
	"ServerStorage",
	"StarterGui",
	"StarterPack",
	"StarterPlayer",
	"Teams",
	"SoundService",
}

local SyncClient = {}
SyncClient.IsActive = false
SyncClient.IsConnected = false
SyncClient.SyncMode = "bidirectional"
SyncClient.SyncRules = {} :: { any }
SyncClient.StudioLocks = {} :: { [string]: number }
SyncClient.ActiveIncomingTx = {} :: { [string]: boolean }
SyncClient.PendingTx = {} :: { [string]: boolean }
SyncClient.InstanceTroves = {} :: { [Instance]: any }
SyncClient.CachedPaths = {} :: { [Instance]: string }
SyncClient.LastSyncedSource = {} :: { [string]: string }
SyncClient.Buffer = {} :: { [string]: any }
SyncClient.DebounceTime = 0.05
SyncClient.Network = nil :: any
SyncClient._mainTrove = Trove.new()
SyncClient._listenersTrove = SyncClient._mainTrove:Extend()

function SyncClient.init(networkClient: any)
	SyncClient.Network = networkClient

	SyncClient._mainTrove:Connect(networkClient.OnMessage, function(payload: any)
		if payload.action == "SYNC_HANDSHAKE" then
			SyncClient.IsConnected = true
			local data = payload.data or {}
			if data.syncMode then
				SyncClient.SyncMode = data.syncMode
			end
			if data.sync then
				SyncClient.SyncRules = data.sync
			end
			print("[Rovue SyncClient] 🤝 Handshake initialized! SyncMode:", SyncClient.SyncMode)
			SyncClient.setupListeners()
		else
			SyncClient.handleIncomingPayload(payload)
		end
	end)

	-- Fast buffer flushing loop for Studio -> Disk changes
	task.spawn(function()
		while true do
			task.wait(SyncClient.DebounceTime)
			if SyncClient.IsActive and SyncClient.IsConnected then
				SyncClient.flushBuffer()
			end
		end
	end)
end

function SyncClient.setupListeners()
	SyncClient._listenersTrove:Clean()
	table.clear(SyncClient.InstanceTroves)
	table.clear(SyncClient.StudioLocks)
	table.clear(SyncClient.CachedPaths)
	table.clear(SyncClient.Buffer)
	SyncClient.IsActive = true

	SyncClient.setupTagListeners()

	local containers = SyncClient.getStudioContainers()
	for _, container in ipairs(containers) do
		SyncClient.bindContainer(container)
	end

	-- ScriptEditorService live typing listener
	pcall(function()
		local ses = ScriptEditorService :: any
		if ses and ses.TextDocumentDidChange then
			SyncClient._listenersTrove:Connect(ses.TextDocumentDidChange, function(document: any, _changes: any)
				if not SyncClient.IsActive or not SyncClient.IsConnected then return end
				local scriptInst = document:GetScript()
				if scriptInst and SyncClient.isInstanceInSyncScope(scriptInst) then
					local debugId = scriptInst:GetDebugId()
					if SyncClient.ActiveIncomingTx[debugId] or SyncClient.PendingTx[debugId] then return end
					if SyncClient.StudioLocks[debugId] and os.clock() < SyncClient.StudioLocks[debugId] then return end

					local currentSource = scriptInst.Source
					if SyncClient.LastSyncedSource[debugId] and SyncClient.LastSyncedSource[debugId] == currentSource then
						return
					end

					SyncClient.queueInstanceChange(scriptInst, "SOURCE_EDIT")
				end
			end)
		end
	end)
end

function SyncClient.bindContainer(container: Instance)
	if not container then return end

	SyncClient.bindInstance(container)

	SyncClient._listenersTrove:Connect(container.DescendantAdded, function(descendant)
		if not SyncClient.IsActive then return end
		SyncClient.bindInstance(descendant)
		if SyncClient.isInstanceInSyncScope(descendant) then
			SyncClient.queueInstanceChange(descendant, "ADD")
		end
	end)

	SyncClient._listenersTrove:Connect(container.DescendantRemoving, function(descendant)
		if not SyncClient.IsActive then return end
		if SyncClient.isInstanceInSyncScope(descendant) then
			SyncClient.queueInstanceRemove(descendant)
		end
		SyncClient.unbindInstance(descendant)
	end)

	for _, child in ipairs(container:GetDescendants()) do
		SyncClient.bindInstance(child)
	end
end

function SyncClient.bindInstance(inst: Instance)
	if not inst or SyncClient.InstanceTroves[inst] then return end

	local instTrove = SyncClient._listenersTrove:Extend()
	SyncClient.InstanceTroves[inst] = instTrove
	SyncClient.CachedPaths[inst] = inst:GetFullName()

	local lastTagSet = {}
	for _, tag in ipairs(CollectionService:GetTags(inst)) do
		lastTagSet[tag] = true
	end

	local function checkTags()
		if not SyncClient.IsActive or not SyncClient.IsConnected then return end
		local currentTags = CollectionService:GetTags(inst)
		local currentSet = {}
		local changed = false

		for _, tag in ipairs(currentTags) do
			currentSet[tag] = true
			if not lastTagSet[tag] then changed = true end
		end
		for tag, _ in pairs(lastTagSet) do
			if not currentSet[tag] then changed = true end
		end

		if changed then
			lastTagSet = currentSet
			local debugId = inst:GetDebugId()
			if SyncClient.ActiveIncomingTx[debugId] or SyncClient.PendingTx[debugId] then return end
			if SyncClient.StudioLocks[debugId] and os.clock() < SyncClient.StudioLocks[debugId] then return end
			if SyncClient.isInstanceInSyncScope(inst) then
				print("[Rovue SyncClient] 🏷️ CollectionService Tags Changed on:", inst:GetFullName())
				SyncClient.queueTagsChange(inst)
			end
		end
	end

	instTrove:Connect(inst.Changed, function(property)
		checkTags()

		if not SyncClient.IsActive or not SyncClient.IsConnected then return end
		local debugId = inst:GetDebugId()
		if SyncClient.ActiveIncomingTx[debugId] or SyncClient.PendingTx[debugId] then return end
		if SyncClient.StudioLocks[debugId] and os.clock() < SyncClient.StudioLocks[debugId] then return end

		if property == "Name" then
			local oldPath = SyncClient.CachedPaths[inst]
			local newPath = inst:GetFullName()
			SyncClient.CachedPaths[inst] = newPath

			if oldPath and oldPath ~= newPath and SyncClient.isInstanceInSyncScope(inst) then
				SyncClient.queueInstanceRename(inst, oldPath, newPath)
			end
		elseif property == "Parent" then
			if not inst.Parent then return end

			if SyncClient.isInstanceInSyncScope(inst) then
				SyncClient.queuePropertyChange(inst, "Parent")
			else
				SyncClient.queueInstanceRemove(inst)
				SyncClient.unbindInstance(inst)
			end
		else
			if SyncClient.isInstanceInSyncScope(inst) then
				if inst:IsA("ValueBase") then
					print("[Rovue SyncClient] 📝 ValueBase Changed on:", inst:GetFullName())
					SyncClient.queuePropertyChange(inst, "Value")
				else
					print("[Rovue SyncClient] 📝 Property Changed:", property, "on:", inst:GetFullName())
					SyncClient.queuePropertyChange(inst, property)
				end
			end
		end
	end)

	instTrove:Connect(inst.AttributeChanged, function(attrName)
		checkTags()

		if not SyncClient.IsActive or not SyncClient.IsConnected then return end
		local debugId = inst:GetDebugId()
		if SyncClient.ActiveIncomingTx[debugId] or SyncClient.PendingTx[debugId] then return end
		if SyncClient.StudioLocks[debugId] and os.clock() < SyncClient.StudioLocks[debugId] then return end

		if SyncClient.isInstanceInSyncScope(inst) then
			print("[Rovue SyncClient] ⚡ AttributeChanged:", attrName, "on:", inst:GetFullName())
			SyncClient.queueAttributeChange(inst, attrName)
		end
	end)
end

function SyncClient.unbindInstance(inst: Instance)
	local trove = SyncClient.InstanceTroves[inst]
	if trove then
		SyncClient.InstanceTroves[inst] = nil
		SyncClient.CachedPaths[inst] = nil
		trove:Clean()
	end
end

function SyncClient.setupTagListeners()
	local boundTags = {}

	local function watchTag(tagName: string)
		if boundTags[tagName] then return end
		boundTags[tagName] = true

		pcall(function()
			SyncClient._listenersTrove:Connect(CollectionService:GetInstanceAddedSignal(tagName), function(inst)
				if not SyncClient.IsActive or not SyncClient.IsConnected then return end
				if SyncClient.isInstanceInSyncScope(inst) then
					local debugId = inst:GetDebugId()
					if SyncClient.ActiveIncomingTx[debugId] or SyncClient.PendingTx[debugId] then return end
					if SyncClient.StudioLocks[debugId] and os.clock() < SyncClient.StudioLocks[debugId] then return end
					print("[Rovue SyncClient] 🏷️ Tag ADDED:", tagName, "to:", inst:GetFullName())
					SyncClient.queueTagsChange(inst)
				end
			end)

			SyncClient._listenersTrove:Connect(CollectionService:GetInstanceRemovedSignal(tagName), function(inst)
				if not SyncClient.IsActive or not SyncClient.IsConnected then return end
				if SyncClient.isInstanceInSyncScope(inst) then
					local debugId = inst:GetDebugId()
					if SyncClient.ActiveIncomingTx[debugId] or SyncClient.PendingTx[debugId] then return end
					if SyncClient.StudioLocks[debugId] and os.clock() < SyncClient.StudioLocks[debugId] then return end
					print("[Rovue SyncClient] 🏷️ Tag REMOVED:", tagName, "from:", inst:GetFullName())
					SyncClient.queueTagsChange(inst)
				end
			end)
		end)
	end

	pcall(function()
		for _, tagName in ipairs(CollectionService:GetAllTags()) do
			watchTag(tagName)
		end
	end)

	SyncClient._listenersTrove:Connect(RunService.Heartbeat, function()
		if not SyncClient.IsActive or not SyncClient.IsConnected then return end
		pcall(function()
			for _, tagName in ipairs(CollectionService:GetAllTags()) do
				watchTag(tagName)
			end
		end)
	end)
end

function SyncClient.getStudioContainers(): { Instance }
	local containers = {}
	local seen = {}

	-- Imported Rovue projects provide explicit sync targets. Prefer those targets
	-- over a maintained service allowlist so custom scopes do not require code changes.
	if #SyncClient.SyncRules > 0 then
		for _, rule in ipairs(SyncClient.SyncRules) do
			local targetPath = rule.target or rule.roblox
			if targetPath then
				local target = SyncClient.resolvePath(targetPath)
				if target and not seen[target] then
					seen[target] = true
					table.insert(containers, target)
				end
			end
		end
		if #containers > 0 then
			return containers
		end
	end

	for _, serviceName in ipairs(DEFAULT_SERVICES) do
		local service = game:GetService(serviceName) or game:FindFirstChild(serviceName)
		if service and not seen[service] then
			seen[service] = true
			table.insert(containers, service)
		end
	end
	return containers
end

function SyncClient.isInstanceInSyncScope(inst: Instance): boolean
	if not inst or not inst.Parent then return false end

	if #SyncClient.SyncRules > 0 then
		for _, rule in ipairs(SyncClient.SyncRules) do
			local targetPath = rule.target or rule.roblox
			if targetPath then
				local targetInst = SyncClient.resolvePath(targetPath)
				if targetInst and (inst == targetInst or inst:IsDescendantOf(targetInst)) then
					return true
				end
				local instPath = inst:GetFullName()
				local normTarget = string.gsub(targetPath, "^game%.", "")
				normTarget = string.gsub(normTarget, "/", ".")
				if instPath == normTarget or string.find(instPath, "^" .. normTarget .. "%.") then
					return true
				end
			end
		end
		return false
	end

	for _, serviceName in ipairs(DEFAULT_SERVICES) do
		local service = game:GetService(serviceName)
		if service and (inst == service or inst:IsDescendantOf(service)) then
			return true
		end
	end
	return false
end

function SyncClient.queuePropertyChange(inst: Instance, propName: string)
	if not inst or not SyncClient.isInstanceInSyncScope(inst) then return end
	if propName == "Parent" or propName == "Name" or propName == "ClassName" then return end

	local key = inst:GetDebugId()
	local item = SyncClient.Buffer[key] or {
		action = "UPDATE",
		instance = inst,
		properties = {},
		attributes = {},
		tags = nil,
		timestamp = os.clock(),
	}

	pcall(function()
		local val = (inst :: any)[propName]
		if val ~= nil then
			item.properties[propName] = val
		end
	end)

	SyncClient.Buffer[key] = item
end

function SyncClient.queueAttributeChange(inst: Instance, attrName: string)
	if not inst or not SyncClient.isInstanceInSyncScope(inst) then return end

	local key = inst:GetDebugId()
	local item = SyncClient.Buffer[key] or {
		action = "UPDATE",
		instance = inst,
		properties = {},
		attributes = {},
		tags = nil,
		timestamp = os.clock(),
	}

	pcall(function()
		item.attributes[attrName] = inst:GetAttribute(attrName)
	end)

	SyncClient.Buffer[key] = item
end

function SyncClient.queueTagsChange(inst: Instance)
	if not inst or not SyncClient.isInstanceInSyncScope(inst) then return end

	local key = inst:GetDebugId()
	local item = SyncClient.Buffer[key] or {
		action = "UPDATE",
		instance = inst,
		properties = {},
		attributes = {},
		tags = nil,
		timestamp = os.clock(),
	}

	pcall(function()
		item.tags = CollectionService:GetTags(inst)
	end)

	SyncClient.Buffer[key] = item
end

function SyncClient.queueInstanceChange(inst: Instance, detail: string?)
	if not inst or not SyncClient.isInstanceInSyncScope(inst) then return end
	SyncClient.queuePropertyChange(inst, detail or "")
end

function SyncClient.queueInstanceRemove(inst: Instance)
	if not inst then return end
	local robloxPath = SyncClient.CachedPaths[inst] or inst:GetFullName()
	local key = inst:GetDebugId()

	if robloxPath and robloxPath ~= "game" then
		SyncClient.Buffer[key] = {
			action = "REMOVE",
			robloxPath = robloxPath,
			timestamp = os.clock(),
		}
	end
end

function SyncClient.queueInstanceRename(inst: Instance, oldPath: string, newPath: string)
	if not inst then return end
	local key = inst:GetDebugId()
	SyncClient.Buffer[key] = {
		action = "RENAME",
		instance = inst,
		oldPath = oldPath,
		newPath = newPath,
		timestamp = os.clock(),
	}
end

function SyncClient.flushBuffer()
	if SyncClient.SyncMode == "toStudio" or SyncClient.SyncMode == "manual" then
		table.clear(SyncClient.Buffer)
		return
	end

	for key, item in pairs(SyncClient.Buffer) do
		SyncClient.Buffer[key] = nil
		if item.action == "UPDATE" then
			local inst = item.instance :: Instance
			if inst and inst.Parent then
				local robloxPath = inst:GetFullName()
				if inst:IsA("LuaSourceContainer") then
					print("[Rovue SyncClient] 📤 Pushing UPDATE_SCRIPT for:", robloxPath)
					SyncClient.Network:Send("UPDATE_SCRIPT", {
						path = robloxPath,
						content = (inst :: any).Source,
					})
				else
					print("[Rovue SyncClient] 📤 Pushing UPDATE_PROPERTY for:", robloxPath)

					local serializedProps = {}
					for k, v in pairs(item.properties or {}) do
						serializedProps[k] = Serializer.serializeValue(v)
					end

					local serializedAttrs = {}
					for k, v in pairs(item.attributes or {}) do
						if v ~= nil then
							serializedAttrs[k] = Serializer.serializeValue(v)
						end
					end

					SyncClient.Network:Send("CREATE_INSTANCE", {
						path = robloxPath,
						ClassName = inst.ClassName,
						Properties = serializedProps,
						Attributes = serializedAttrs,
						Tags = item.tags or CollectionService:GetTags(inst),
					})
				end
			end
		elseif item.action == "REMOVE" then
			print("[Rovue SyncClient] 📤 Pushing REMOVE_INSTANCE for:", item.robloxPath)
			SyncClient.Network:Send("REMOVE_INSTANCE", {
				path = item.robloxPath,
			})
		elseif item.action == "RENAME" then
			print("[Rovue SyncClient] 📤 Pushing RENAME_INSTANCE from:", item.oldPath, "to:", item.newPath)
			SyncClient.Network:Send("RENAME_INSTANCE", {
				oldPath = item.oldPath,
				newPath = item.newPath,
				newName = item.instance and item.instance.Name,
			})
		end
	end
end

function SyncClient.handleIncomingPayload(payload: any)
	if not payload or not payload.action or payload.source == "STUDIO" then
		return
	end

	if SyncClient.SyncMode == "toDisk" or SyncClient.SyncMode == "manual" then
		return
	end

	local action = payload.action
	local data = payload.data
	if not data then return end

	if action == "UPDATE_SCRIPT" then
		local pathStr = data.path
		local content = data.content
		local instance = SyncClient.resolvePath(pathStr)
		if instance and instance:IsA("LuaSourceContainer") then
			SyncClient.lockInstance(instance, 1.5)
			SyncClient.applyScriptSource(instance :: LuaSourceContainer, content)
			print("[Rovue SyncClient] 📝 Updated script content for:", pathStr)
		end
	elseif action == "CREATE_INSTANCE" or action == "UPDATE_PROPERTY" then
		local pathStr = data.path
		local className = data.ClassName or "Folder"
		local properties = data.Properties or data.properties or {}
		local propertyTypes = data.PropertyTypes or data.propertyTypes or {}
		local attributes = data.Attributes or data.attributes or {}
		local tags = data.Tags or data.tags or {}

		local instance = SyncClient.getOrCreatePath(pathStr, className)
		if instance then
			SyncClient.lockInstance(instance, 1.5)

			for k, v in pairs(properties) do
				if k ~= "ClassName" and k ~= "Name" and k ~= "Parent" then
					pcall(function()
						local current = (instance :: any)[k]
						(instance :: any)[k] = Serializer.deserializeValue(current, v, SyncClient.resolvePath, propertyTypes[k])
					end)
				end
			end

			for ak, av in pairs(attributes) do
				pcall(function()
					local current = instance:GetAttribute(ak)
					instance:SetAttribute(ak, Serializer.deserializeValue(current, av))
				end)
			end

			for _, tag in ipairs(tags) do
				pcall(function()
					CollectionService:AddTag(instance, tag)
				end)
			end

			print("[Rovue SyncClient] ✨ Synced instance:", pathStr, "(" .. className .. ")")
		end
	elseif action == "REMOVE_INSTANCE" then
		local pathStr = data.path
		local instance = SyncClient.resolvePath(pathStr)
		if instance then
			SyncClient.lockInstance(instance, 1.5)
			SyncClient.unbindInstance(instance)
			instance:Destroy()
			print("[Rovue SyncClient] 🗑️ Successfully removed instance:", pathStr)
		else
			warn("[Rovue SyncClient] ⚠️ REMOVE_INSTANCE failed to resolve path:", pathStr)
		end
	elseif action == "RENAME_INSTANCE" then
		local pathStr = data.oldPath or data.path
		local newName = data.newName
		local instance = SyncClient.resolvePath(pathStr)
		if instance and newName then
			SyncClient.lockInstance(instance, 1.5)
			instance.Name = newName
			print("[Rovue SyncClient] ✏️ Renamed instance to:", newName)
		end
	end
end

function SyncClient.lockInstance(inst: Instance, duration: number?)
	local debugId = inst:GetDebugId()
	SyncClient.StudioLocks[debugId] = os.clock() + (duration or 1.5)
end

function SyncClient.isLocked(inst: Instance): boolean
	local debugId = inst:GetDebugId()
	local lockUntil = SyncClient.StudioLocks[debugId]
	if lockUntil then
		if os.clock() < lockUntil then
			return true
		else
			SyncClient.StudioLocks[debugId] = nil
		end
	end
	return false
end

function SyncClient.applyScriptSource(scriptInst: LuaSourceContainer, newSource: string)
	local debugId = scriptInst:GetDebugId()
	SyncClient.LastSyncedSource[debugId] = newSource

	pcall(function()
		(scriptInst :: any).Source = newSource
	end)

	pcall(function()
		local ses = ScriptEditorService :: any
		if ses then
			local doc = nil
			pcall(function()
				if ses.FindScriptDocument then
					doc = ses:FindScriptDocument(scriptInst)
				elseif ses.FindScriptDocumentAsync then
					doc = ses:FindScriptDocumentAsync(scriptInst)
				end
			end)

			if doc and ses.UpdateSourceAsync then
				pcall(function()
					ses:UpdateSourceAsync(scriptInst, function(_)
						return newSource
					end)
				end)
			end
		end
	end)
end

function SyncClient.stop()
	SyncClient.IsActive = false
	SyncClient.IsConnected = false
	SyncClient._mainTrove:Clean()
	table.clear(SyncClient.InstanceTroves)
	table.clear(SyncClient.StudioLocks)
	table.clear(SyncClient.CachedPaths)
	table.clear(SyncClient.Buffer)
end

function SyncClient.resolvePath(pathStr: string): Instance?
	if not pathStr or pathStr == "" then
		return nil
	end
	local normalized = string.gsub(pathStr, "%.", "/")
	local parts = string.split(normalized, "/")
	local current: Instance? = game

	for _, part in ipairs(parts) do
		if part == "" or part == "." or part == "game" or part == "DataModel" then
			continue
		end
		if current then
			local child = current:FindFirstChild(part)
			if not child and current:IsA("ServiceProvider") then
				pcall(function()
					child = (current :: any):GetService(part)
				end)
			end
			current = child
		end
	end
	return current
end

function SyncClient.getOrCreatePath(pathStr: string, className: string): Instance?
	if not pathStr or pathStr == "" then
		return nil
	end
	local normalized = string.gsub(pathStr, "%.", "/")
	local parts = string.split(normalized, "/")
	local current: Instance = game

	for i, part in ipairs(parts) do
		if part == "" or part == "." or part == "game" or part == "DataModel" then
			continue
		end
		local child = current:FindFirstChild(part)
		if not child and current:IsA("ServiceProvider") then
			pcall(function()
				child = (current :: any):GetService(part)
			end)
		end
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

return SyncClient
