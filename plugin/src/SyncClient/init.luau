--!strict
--[[
	SyncClient
	Full WebSocket Core Sync Engine for Rovue with Trove, directional echo guards, and DataModel Listeners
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

local IGNORED_PATHS = {
	"Workspace/Camera",
}

local SyncClient = {}
SyncClient.IsActive = false
SyncClient.IsConnected = false
SyncClient.SyncMode = "bidirectional"
SyncClient.SyncRoots = true
SyncClient.Verbose = false
SyncClient.SyncRules = {} :: { any }
SyncClient.EchoLocks = {} :: { [string]: any }
SyncClient.ExpectedProperties = {} :: { [string]: any }
SyncClient.ExpectedAttributes = {} :: { [string]: any }
SyncClient.ExpectedTags = {} :: { [string]: any }
SyncClient.ApplyingIncoming = {} :: { [string]: number }
SyncClient.ApplyingIncomingIds = {} :: { [string]: number }
SyncClient.LastIncomingApply = {} :: { [string]: number }
SyncClient.ActiveIncomingTx = {} :: { [string]: boolean }
SyncClient.PendingTx = {} :: { [string]: boolean }
SyncClient.PendingReferences = {} :: { any }
SyncClient.ObjectValues = {} :: { [Instance]: boolean }
SyncClient.InstanceTroves = {} :: { [Instance]: any }
SyncClient.CachedPaths = {} :: { [Instance]: string }
SyncClient.LastSyncedSource = {} :: { [string]: string }
SyncClient.Buffer = {} :: { [string]: any }
SyncClient.DebounceTime = 0.05
SyncClient.Network = nil :: any
SyncClient._mainTrove = Trove.new()
SyncClient._listenersTrove = SyncClient._mainTrove:Extend()

local ECHO_LOCK_SECONDS = 1

function SyncClient.log(...: any)
	if SyncClient.Verbose then
		print(...)
	end
end

local function fingerprint(value: any): string
	local serialized = Serializer.serializeValue(value)
	if type(serialized) == "table" then
		local keys = {}
		for key, _ in pairs(serialized) do
			table.insert(keys, tostring(key))
		end
		table.sort(keys)
		local parts = {}
		for _, key in ipairs(keys) do
			table.insert(parts, key .. "=" .. tostring(serialized[key]))
		end
		return table.concat(parts, ";")
	end
	return typeof(serialized) .. ":" .. tostring(serialized)
end

local function tagsFingerprint(tags: { string }): string
	local sorted = table.clone(tags)
	table.sort(sorted)
	return fingerprint(sorted)
end

function SyncClient.pathKey(pathStr: string): string
	local normalized = string.gsub(pathStr or "", "\\\\", "/")
	normalized = string.gsub(normalized, "%.", "/")
	if normalized == "" or normalized == "game" or normalized == "DataModel" then
		return "game"
	end
	if not string.find(normalized, "^game/") and not string.find(normalized, "^DataModel/") then
		normalized = "game/" .. normalized
	end
	normalized = string.gsub(normalized, "^DataModel/", "game/")
	return string.gsub(normalized, "/+", "/")
end

function SyncClient.instanceKey(inst: Instance): string
	return SyncClient.pathKey(inst:GetFullName())
end

function SyncClient.canonicalPropertyName(inst: Instance, property: string): string
	if property == "Disabled" and inst:IsA("LuaSourceContainer") then
		return "Enabled"
	end
	return property
end

function SyncClient.pruneEchoState()
	local now = os.clock()
	for key, lock in pairs(SyncClient.EchoLocks) do
		if lock.expiresAt <= now then
			SyncClient.EchoLocks[key] = nil
		end
	end
	for _, expectedMap in ipairs({ SyncClient.ExpectedProperties, SyncClient.ExpectedAttributes }) do
		for key, properties in pairs(expectedMap) do
			for property, expected in pairs(properties) do
				if expected.expiresAt <= now then
					properties[property] = nil
				end
			end
			if next(properties) == nil then
				expectedMap[key] = nil
			end
		end
	end
	for key, expected in pairs(SyncClient.ExpectedTags) do
		if expected.expiresAt <= now then
			SyncClient.ExpectedTags[key] = nil
		end
	end
end

function SyncClient.markStudioOriginPath(pathStr: string)
	SyncClient.pruneEchoState()
	SyncClient.EchoLocks[SyncClient.pathKey(pathStr)] = {
		direction = "STUDIO_TO_DISK",
		expiresAt = os.clock() + ECHO_LOCK_SECONDS,
	}
end

function SyncClient.markStudioOrigin(inst: Instance)
	SyncClient.markStudioOriginPath(inst:GetFullName())
end

function SyncClient.shouldIgnoreIncomingPath(pathStr: string): boolean
	SyncClient.pruneEchoState()
	local lock = SyncClient.EchoLocks[SyncClient.pathKey(pathStr)]
	return lock ~= nil and lock.direction == "STUDIO_TO_DISK"
end

function SyncClient.incomingMatchesExpected(payload: any): boolean
	local data = payload.data or {}
	local instance = SyncClient.resolvePath(data.path or "")
	if not instance then return true end
	local key = SyncClient.instanceKey(instance)
	local expectedProperties = SyncClient.ExpectedProperties[key] or {}
	local properties = data.Properties or {}
	local propertyTypes = data.PropertyTypes or {}
	for property, value in pairs(properties) do
		local canonical = SyncClient.canonicalPropertyName(instance, property)
		local expected = expectedProperties[canonical]
		if not expected then
			return false
		end
		local ok, decoded = pcall(function()
			return Serializer.deserializeValue((instance :: any)[property], value, SyncClient.resolvePath, propertyTypes[property])
		end)
		if not ok or fingerprint(decoded) ~= expected.fingerprint then
			return false
		end
	end
	local expectedAttributes = SyncClient.ExpectedAttributes[key] or {}
	for attribute, value in pairs(data.Attributes or {}) do
		local expected = expectedAttributes[attribute]
		if not expected or fingerprint(value) ~= expected.fingerprint then
			return false
		end
	end
	for _, attribute in ipairs(data.RemovedAttributes or {}) do
		local expected = expectedAttributes[attribute]
		if not expected or fingerprint(nil) ~= expected.fingerprint then
			return false
		end
	end
	if data.Tags ~= nil then
		local expectedTags = SyncClient.ExpectedTags[key]
		if not expectedTags or tagsFingerprint(data.Tags or {}) ~= expectedTags.fingerprint then
			return false
		end
	end
	if payload.action == "UPDATE_SCRIPT" and instance:IsA("LuaSourceContainer") then
		return data.content == SyncClient.LastSyncedSource[instance:GetDebugId()]
	end
	return true
end

function SyncClient.rememberExpectedProperty(inst: Instance, property: string)
	local key = SyncClient.instanceKey(inst)
	local canonical = SyncClient.canonicalPropertyName(inst, property)
	local ok, value = pcall(function()
		if canonical == "Enabled" and property == "Disabled" then
			return not (inst :: any).Disabled
		end
		return (inst :: any)[property]
	end)
	if not ok then return end
	local properties = SyncClient.ExpectedProperties[key] or {}
	properties[canonical] = {
		fingerprint = fingerprint(value),
		expiresAt = os.clock() + ECHO_LOCK_SECONDS,
	}
	SyncClient.ExpectedProperties[key] = properties
end

function SyncClient.shouldIgnorePropertyChange(inst: Instance, property: string): boolean
	SyncClient.pruneEchoState()
	local debugId = inst:GetDebugId()
	local key = SyncClient.instanceKey(inst)

	-- Generic echo guard: if this instance was modified or created by the server
	-- recently, all cascading property changes fired by Roblox are suppressed.
	local lastApply = SyncClient.LastIncomingApply[debugId] or SyncClient.LastIncomingApply[key]
	if lastApply and (os.clock() - lastApply) < ECHO_LOCK_SECONDS then
		return true
	end

	if (SyncClient.ApplyingIncomingIds[debugId] or 0) > 0
		or (SyncClient.ApplyingIncoming[key] or 0) > 0 then
		return true
	end
	local canonical = SyncClient.canonicalPropertyName(inst, property)
	local properties = SyncClient.ExpectedProperties[key]
	local expected = properties and properties[canonical]
	if not expected then return false end
	properties[canonical] = nil
	if next(properties) == nil then
		SyncClient.ExpectedProperties[key] = nil
	end
	local ok, value = pcall(function()
		if canonical == "Enabled" and property == "Disabled" then
			return not (inst :: any).Disabled
		end
		return (inst :: any)[property]
	end)
	return ok and fingerprint(value) == expected.fingerprint
end

function SyncClient.rememberExpectedAttribute(inst: Instance, attrName: string)
	local key = SyncClient.instanceKey(inst)
	local attributes = SyncClient.ExpectedAttributes[key] or {}
	attributes[attrName] = {
		fingerprint = fingerprint(inst:GetAttribute(attrName)),
		expiresAt = os.clock() + ECHO_LOCK_SECONDS,
	}
	SyncClient.ExpectedAttributes[key] = attributes
end

function SyncClient.shouldIgnoreAttributeChange(inst: Instance, attrName: string): boolean
	SyncClient.pruneEchoState()
	local debugId = inst:GetDebugId()
	local key = SyncClient.instanceKey(inst)

	local lastApply = SyncClient.LastIncomingApply[debugId] or SyncClient.LastIncomingApply[key]
	if lastApply and (os.clock() - lastApply) < ECHO_LOCK_SECONDS then
		return true
	end

	if (SyncClient.ApplyingIncomingIds[debugId] or 0) > 0
		or (SyncClient.ApplyingIncoming[key] or 0) > 0 then
		return true
	end
	local attributes = SyncClient.ExpectedAttributes[key]
	local expected = attributes and attributes[attrName]
	if not expected then return false end
	attributes[attrName] = nil
	if next(attributes) == nil then
		SyncClient.ExpectedAttributes[key] = nil
	end
	return fingerprint(inst:GetAttribute(attrName)) == expected.fingerprint
end

function SyncClient.rememberExpectedTags(inst: Instance)
	SyncClient.ExpectedTags[SyncClient.instanceKey(inst)] = {
		fingerprint = tagsFingerprint(CollectionService:GetTags(inst)),
		expiresAt = os.clock() + ECHO_LOCK_SECONDS,
	}
end

function SyncClient.shouldIgnoreTagsChange(inst: Instance): boolean
	SyncClient.pruneEchoState()
	local debugId = inst:GetDebugId()
	local key = SyncClient.instanceKey(inst)

	local lastApply = SyncClient.LastIncomingApply[debugId] or SyncClient.LastIncomingApply[key]
	if lastApply and (os.clock() - lastApply) < ECHO_LOCK_SECONDS then
		return true
	end

	if (SyncClient.ApplyingIncomingIds[debugId] or 0) > 0
		or (SyncClient.ApplyingIncoming[key] or 0) > 0 then
		return true
	end
	local expected = SyncClient.ExpectedTags[key]
	if not expected then return false end
	SyncClient.ExpectedTags[key] = nil
	return tagsFingerprint(CollectionService:GetTags(inst)) == expected.fingerprint
end

function SyncClient.beginIncomingApply(inst: Instance)
	SyncClient.pruneEchoState()
	local key = SyncClient.instanceKey(inst)
	local debugId = inst:GetDebugId()
	local now = os.clock()
	SyncClient.LastIncomingApply[debugId] = now
	SyncClient.LastIncomingApply[key] = now
	SyncClient.ApplyingIncomingIds[debugId] = (SyncClient.ApplyingIncomingIds[debugId] or 0) + 1
	SyncClient.ApplyingIncoming[key] = (SyncClient.ApplyingIncoming[key] or 0) + 1
	SyncClient.EchoLocks[key] = {
		direction = "DISK_TO_STUDIO",
		expiresAt = now + ECHO_LOCK_SECONDS,
	}
end

function SyncClient.endIncomingApply(inst: Instance, keyOverride: string?)
	local key = keyOverride or SyncClient.instanceKey(inst)
	local debugId = inst:GetDebugId()
	local now = os.clock()
	SyncClient.LastIncomingApply[debugId] = now
	SyncClient.LastIncomingApply[key] = now
	local idCount = SyncClient.ApplyingIncomingIds[debugId] or 1
	if idCount <= 1 then
		SyncClient.ApplyingIncomingIds[debugId] = nil
	else
		SyncClient.ApplyingIncomingIds[debugId] = idCount - 1
	end
	local count = SyncClient.ApplyingIncoming[key] or 1
	if count <= 1 then
		SyncClient.ApplyingIncoming[key] = nil
	else
		SyncClient.ApplyingIncoming[key] = count - 1
	end
end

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
			if data.syncRoots ~= nil then
				SyncClient.SyncRoots = data.syncRoots
			end
			if data.reflectionProperties then
				Serializer.ReflectionProperties = data.reflectionProperties
			end
			SyncClient.Verbose = data.verbose == true
			SyncClient.log("[Rovue SyncClient] Handshake initialized! SyncMode:", SyncClient.SyncMode, "SyncRoots:", SyncClient.SyncRoots)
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
	table.clear(SyncClient.EchoLocks)
	table.clear(SyncClient.ExpectedProperties)
	table.clear(SyncClient.ExpectedAttributes)
	table.clear(SyncClient.ExpectedTags)
	table.clear(SyncClient.ApplyingIncoming)
	table.clear(SyncClient.ApplyingIncomingIds)
	table.clear(SyncClient.CachedPaths)
	table.clear(SyncClient.Buffer)
	table.clear(SyncClient.PendingReferences)
	table.clear(SyncClient.ObjectValues)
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
					if SyncClient.shouldIgnorePropertyChange(scriptInst, "Source") then return end

					local debugId = scriptInst:GetDebugId()
					if SyncClient.ActiveIncomingTx[debugId] or SyncClient.PendingTx[debugId] then return end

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
		local cachedPath = SyncClient.CachedPaths[descendant]
		local wasInScope = cachedPath ~= nil and SyncClient.isPathInSyncScope(cachedPath)
		if wasInScope then
			SyncClient.clearReferencesToInstance(descendant, false)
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
	if inst:IsA("ObjectValue") then
		SyncClient.ObjectValues[inst] = true
	end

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
			if SyncClient.shouldIgnoreTagsChange(inst) then return end
			if SyncClient.isInstanceInSyncScope(inst) then
				SyncClient.log("[Rovue SyncClient] CollectionService Tags Changed on:", inst:GetFullName())
				SyncClient.queueTagsChange(inst)
			end
		end
	end

	instTrove:Connect(inst.Changed, function(property)
		checkTags()

		if not SyncClient.IsActive or not SyncClient.IsConnected then return end
		local debugId = inst:GetDebugId()
		if SyncClient.ActiveIncomingTx[debugId] or SyncClient.PendingTx[debugId] then return end
		if SyncClient.shouldIgnorePropertyChange(inst, property) then return end

		if property == "Name" then
			local oldPath = SyncClient.CachedPaths[inst]
			local newPath = inst:GetFullName()
			SyncClient.CachedPaths[inst] = newPath

			if oldPath and oldPath ~= newPath and SyncClient.isInstanceInSyncScope(inst) then
				SyncClient.refreshCachedPaths(inst)
				SyncClient.queueInstanceRename(inst, oldPath, newPath)
			end
		elseif property == "Parent" then
			if not inst.Parent then return end

			if SyncClient.isInstanceInSyncScope(inst) then
				local oldPath = SyncClient.CachedPaths[inst]
				local newPath = inst:GetFullName()
				SyncClient.CachedPaths[inst] = newPath
				if oldPath and oldPath ~= newPath then
					SyncClient.refreshCachedPaths(inst)
					SyncClient.queueInstanceRename(inst, oldPath, newPath)
				end
			else
				SyncClient.queueInstanceRemove(inst)
				SyncClient.unbindInstance(inst)
			end
		else
			if SyncClient.isInstanceInSyncScope(inst) then
				if inst:IsA("ValueBase") then
					SyncClient.log("[Rovue SyncClient] ValueBase Changed on:", inst:GetFullName())
					SyncClient.queuePropertyChange(inst, "Value")
				else
					SyncClient.log("[Rovue SyncClient] Property Changed:", property, "on:", inst:GetFullName())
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
		if SyncClient.shouldIgnoreAttributeChange(inst, attrName) then return end

		if SyncClient.isInstanceInSyncScope(inst) then
			SyncClient.log("[Rovue SyncClient] AttributeChanged:", attrName, "on:", inst:GetFullName())
			SyncClient.queueAttributeChange(inst, attrName)
		end
	end)
end

function SyncClient.unbindInstance(inst: Instance)
	local trove = SyncClient.InstanceTroves[inst]
	if trove then
		SyncClient.InstanceTroves[inst] = nil
		SyncClient.CachedPaths[inst] = nil
		SyncClient.ObjectValues[inst] = nil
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
					if SyncClient.shouldIgnoreTagsChange(inst) then return end
					SyncClient.log("[Rovue SyncClient] Tag ADDED:", tagName, "to:", inst:GetFullName())
					SyncClient.queueTagsChange(inst)
				end
			end)

			SyncClient._listenersTrove:Connect(CollectionService:GetInstanceRemovedSignal(tagName), function(inst)
				if not SyncClient.IsActive or not SyncClient.IsConnected then return end
				if SyncClient.isInstanceInSyncScope(inst) then
					local debugId = inst:GetDebugId()
					if SyncClient.ActiveIncomingTx[debugId] or SyncClient.PendingTx[debugId] then return end
					if SyncClient.shouldIgnoreTagsChange(inst) then return end
					SyncClient.log("[Rovue SyncClient] Tag REMOVED:", tagName, "from:", inst:GetFullName())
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
			SyncClient.retryPendingReferences()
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

function SyncClient.isPathIgnored(pathStr: string?): boolean
	if not pathStr or pathStr == "" then return false end
	local normalized = string.gsub(pathStr, "\\\\", "/")
	normalized = string.gsub(normalized, "%.", "/")
	normalized = string.gsub(normalized, "^game/", "")
	normalized = string.gsub(normalized, "^DataModel/", "")

	for _, ignored in ipairs(IGNORED_PATHS) do
		local normIgnored = string.gsub(ignored, "\\\\", "/")
		normIgnored = string.gsub(normIgnored, "%.", "/")
		normIgnored = string.gsub(normIgnored, "^game/", "")
		normIgnored = string.gsub(normIgnored, "^DataModel/", "")
		if normalized == normIgnored or string.find(normalized, "^" .. normIgnored .. "/") then
			return true
		end
	end
	return false
end

function SyncClient.isInstanceIgnored(inst: Instance?): boolean
	if not inst then return false end
	if inst:IsA("Player") or inst:FindFirstAncestorWhichIsA("Player") then
		return true
	end
	if inst:IsA("Camera") and (inst == workspace.CurrentCamera or inst.Parent == workspace) then
		return true
	end
	return SyncClient.isPathIgnored(inst:GetFullName())
end

function SyncClient.isPathInSyncScope(pathStr: string): boolean
	if SyncClient.isPathIgnored(pathStr) then return false end

	local normalized = string.gsub(pathStr or "", "\\\\", "/")
	normalized = string.gsub(normalized, "%.", "/")
	normalized = string.gsub(normalized, "^game/", "")
	if #SyncClient.SyncRules > 0 then
		for _, rule in ipairs(SyncClient.SyncRules) do
			local targetPath = rule.target or rule.roblox
			if targetPath then
				local target = string.gsub(targetPath, "\\\\", "/")
				target = string.gsub(target, "%.", "/")
				target = string.gsub(target, "^game/", "")
				if normalized == target or string.find(normalized, "^" .. target .. "/") then
					return true
				end
			end
		end
		return false
	end
	return true
end

function SyncClient.isInstanceInSyncScope(inst: Instance): boolean
	if not inst or not inst.Parent or SyncClient.isInstanceIgnored(inst) then return false end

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

	local canonicalName, val = Serializer.PropertyRegistry.readCanonical(inst, propName)
	if not canonicalName or val == nil then return end

	local key = inst:GetDebugId()
	local item = SyncClient.Buffer[key] or {
		action = "UPDATE",
		instance = inst,
		properties = {},
		attributes = {},
		tags = nil,
		timestamp = os.clock(),
	}

	item.properties[canonicalName] = val

	if canonicalName == "Source" then
		item.sourceChanged = true
	end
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
		local value = inst:GetAttribute(attrName)
		if value == nil then
			item.removedAttributes = item.removedAttributes or {}
			item.removedAttributes[attrName] = true
			item.attributes[attrName] = nil
		else
			item.attributes[attrName] = Serializer.serializeAttribute(value)
			if item.removedAttributes then
				item.removedAttributes[attrName] = nil
			end
		end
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
	if detail == "SOURCE_EDIT" then
		-- ScriptEditorService reports source edits separately from Instance.Changed.
		-- Keep the source marker while allowing other properties on the same script
		-- to be sent through the metadata/property path.
		SyncClient.queuePropertyChange(inst, "Source")
		local item = SyncClient.Buffer[inst:GetDebugId()]
		if item then
			item.sourceChanged = true
		end
		return
	end
	if detail == "ADD" then
		local key = inst:GetDebugId()
		local allProps = Serializer.serializeAllProperties(inst)
		local item = SyncClient.Buffer[key] or {
			action = "UPDATE",
			instance = inst,
			properties = {},
			attributes = {},
			tags = nil,
			timestamp = os.clock(),
		}
		for k, v in pairs(allProps) do
			item.properties[k] = v
		end
		SyncClient.Buffer[key] = item
		return
	end
	SyncClient.queuePropertyChange(inst, detail or "")
end

function SyncClient.clearReferencesToInstance(target: Instance, suppressSync: boolean)
	-- Iterate the tracked ObjectValue index instead of every descendant of every
	-- container. Removing a large subtree is otherwise quadratic.
	for candidate in pairs(SyncClient.ObjectValues) do
		local candidateValue = candidate :: any
		if candidate.Parent and candidateValue.Value == target then
			if suppressSync then
				SyncClient.beginIncomingApply(candidate)
				candidateValue.Value = nil
				SyncClient.rememberExpectedProperty(candidate, "Value")
				SyncClient.endIncomingApply(candidate)
			else
				candidateValue.Value = nil
				SyncClient.queuePropertyChange(candidate, "Value")
			end
		end
	end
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

function SyncClient.refreshCachedPaths(root: Instance)
	SyncClient.CachedPaths[root] = root:GetFullName()
	for _, descendant in ipairs(root:GetDescendants()) do
		SyncClient.CachedPaths[descendant] = descendant:GetFullName()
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
				SyncClient.markStudioOrigin(inst)
				local sourceChanged = inst:IsA("LuaSourceContainer") and item.sourceChanged == true

				if sourceChanged then
					SyncClient.LastSyncedSource[inst:GetDebugId()] = (inst :: any).Source
					SyncClient.log("[Rovue SyncClient] Pushing UPDATE_SCRIPT for:", robloxPath)
					SyncClient.Network:Send("UPDATE_SCRIPT", {
						path = robloxPath,
						content = (inst :: any).Source,
					})
				end

				for propertyName, _ in pairs(item.properties or {}) do
					SyncClient.rememberExpectedProperty(inst, propertyName)
				end
				for attributeName, _ in pairs(item.attributes or {}) do
					SyncClient.rememberExpectedAttribute(inst, attributeName)
				end
				for attributeName, _ in pairs(item.removedAttributes or {}) do
					SyncClient.rememberExpectedAttribute(inst, attributeName)
				end
				if item.tags ~= nil then
					SyncClient.rememberExpectedTags(inst)
				end

				local serializedProps = {}
				for k, v in pairs(item.properties or {}) do
					if k ~= "Source" then
						serializedProps[k] = Serializer.serializeValue(v)
					end
				end

				local serializedAttrs = {}
				for k, v in pairs(item.attributes or {}) do
					if v ~= nil then
						serializedAttrs[k] = Serializer.serializeValue(v)
					end
				end
				local removedAttrs = {}
				for attrName, _ in pairs(item.removedAttributes or {}) do
					table.insert(removedAttrs, attrName)
				end

				local hasPropertyUpdate = next(serializedProps) ~= nil
					or next(serializedAttrs) ~= nil
					or #removedAttrs > 0
					or item.tags ~= nil
				if hasPropertyUpdate or not sourceChanged then
					SyncClient.log("[Rovue SyncClient] Pushing UPDATE_PROPERTY for:", robloxPath)
					SyncClient.Network:Send("UPDATE_PROPERTY", {
						path = robloxPath,
						ClassName = inst.ClassName,
						Properties = serializedProps,
						Attributes = serializedAttrs,
						RemovedAttributes = removedAttrs,
						Tags = item.tags or CollectionService:GetTags(inst),
					})
				end
			end
		elseif item.action == "REMOVE" then
			SyncClient.markStudioOriginPath(item.robloxPath)
			SyncClient.log("[Rovue SyncClient] Pushing REMOVE_INSTANCE for:", item.robloxPath)
			SyncClient.Network:Send("REMOVE_INSTANCE", {
				path = item.robloxPath,
			})
		elseif item.action == "RENAME" then
			SyncClient.markStudioOriginPath(item.oldPath)
			SyncClient.markStudioOriginPath(item.newPath)
			SyncClient.log("[Rovue SyncClient] Pushing RENAME_INSTANCE from:", item.oldPath, "to:", item.newPath)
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

	local action = payload.action
	local data = payload.data
	if not data then return end

	local isForced = data.force == true or payload.force == true
	if not isForced and (SyncClient.SyncMode == "toDisk" or SyncClient.SyncMode == "manual") then
		return
	end

	local incomingPath = data.path or data.oldPath
	if payload.source == "ROVUE_SERVER"
		and incomingPath
		and SyncClient.shouldIgnoreIncomingPath(incomingPath)
		and SyncClient.incomingMatchesExpected(payload)
	then
		SyncClient.log("[Rovue SyncClient] Ignoring Studio-originated echo for:", incomingPath)
		return
	end

	if action == "UPDATE_SCRIPT" then
		local pathStr = data.path
		local content = data.content
		local instance = SyncClient.resolvePath(pathStr)
		if instance and instance:IsA("LuaSourceContainer") then
			SyncClient.beginIncomingApply(instance)
			SyncClient.applyScriptSource(instance :: LuaSourceContainer, content)
			SyncClient.rememberExpectedProperty(instance, "Source")
			SyncClient.endIncomingApply(instance)
			SyncClient.log("[Rovue SyncClient] Updated script content for:", pathStr)
		end
	elseif action == "CREATE_INSTANCE" or action == "UPDATE_PROPERTY" then
		local pathStr = data.path
		local className = data.ClassName or "Folder"
		local properties = data.Properties or {}
		local propertyTypes = data.PropertyTypes or {}
		local attributes = data.Attributes or {}
		local tags = data.Tags or {}

		local instance = SyncClient.getOrCreatePath(pathStr, className)
		if instance then
			SyncClient.beginIncomingApply(instance)
			local instanceValue = instance :: any

			for k, v in pairs(properties) do
				if k ~= "ClassName" and k ~= "Name" and k ~= "Parent" then
					pcall(function()
						for pendingIndex = #SyncClient.PendingReferences, 1, -1 do
							local pending = SyncClient.PendingReferences[pendingIndex]
							if pending.instance == instance and pending.property == k then
								table.remove(SyncClient.PendingReferences, pendingIndex)
							end
						end
						local current = instanceValue[k]
						local decoded = Serializer.deserializeValue(current, v, SyncClient.resolvePath, propertyTypes[k])
						if propertyTypes[k] == "Instance" and type(v) == "string" and decoded == nil then
							instanceValue[k] = nil
							table.insert(SyncClient.PendingReferences, {
								instance = instance,
								property = k,
								path = v,
							})
						else
							instanceValue[k] = decoded
							SyncClient.rememberExpectedProperty(instance, k)
						end
					end)
				end
			end

			for ak, av in pairs(attributes) do
				pcall(function()
					local current = instance:GetAttribute(ak)
					instance:SetAttribute(ak, Serializer.deserializeAttribute(current, av, SyncClient.resolvePath))
					SyncClient.rememberExpectedAttribute(instance, ak)
				end)
			end
			for existingName, _ in pairs(instance:GetAttributes()) do
				if attributes[existingName] == nil then
					pcall(function()
						instance:SetAttribute(existingName, nil)
						SyncClient.rememberExpectedAttribute(instance, existingName)
					end)
				end
			end

			local desiredTags = {}
			for _, tag in ipairs(tags) do
				desiredTags[tag] = true
			end
			for _, currentTag in ipairs(CollectionService:GetTags(instance)) do
				if not desiredTags[currentTag] then
					pcall(function()
						CollectionService:RemoveTag(instance, currentTag)
					end)
				end
			end
			for _, tag in ipairs(tags) do
				pcall(function()
					CollectionService:AddTag(instance, tag)
				end)
			end
			SyncClient.rememberExpectedTags(instance)

			SyncClient.endIncomingApply(instance)
			SyncClient.retryPendingReferences()
			SyncClient.log("[Rovue SyncClient] Synced instance:", pathStr, "(" .. className .. ")")
		end
	elseif action == "REMOVE_INSTANCE" then
		local pathStr = data.path
		local instance = SyncClient.resolvePath(pathStr)
		if instance then
			local key = SyncClient.instanceKey(instance)
			SyncClient.beginIncomingApply(instance)
			SyncClient.clearReferencesToInstance(instance, true)
			SyncClient.unbindInstance(instance)
			instance:Destroy()
			SyncClient.endIncomingApply(instance, key)
			SyncClient.log("[Rovue SyncClient] Successfully removed instance:", pathStr)
		else
			if SyncClient.Verbose then
				warn("[Rovue SyncClient] REMOVE_INSTANCE failed to resolve path:", pathStr)
			end
		end
	elseif action == "RENAME_INSTANCE" then
		local pathStr = data.oldPath or data.path
		local newPath = data.newPath
		local newName = data.newName
		local instance = SyncClient.resolvePath(pathStr)
		if instance and (newName or newPath) then
			local key = SyncClient.instanceKey(instance)
			SyncClient.beginIncomingApply(instance)
			pcall(function()
				if newPath then
					local normalized = string.gsub(newPath, "\\\\", "/")
					normalized = string.gsub(normalized, "%.", "/")
					local lastSeparator = string.match(normalized, "^.*()/")
					local parentPath = lastSeparator and string.sub(normalized, 1, lastSeparator - 1) or "game"
					local targetParent = SyncClient.resolvePath(parentPath)
					if targetParent then instance.Parent = targetParent end
					newName = string.match(normalized, "([^/]+)$") or newName
				end
				if newName then instance.Name = newName end
			end)
			SyncClient.refreshCachedPaths(instance)
			SyncClient.endIncomingApply(instance, key)
			SyncClient.log("[Rovue SyncClient] Moved/renamed instance to:", newPath or newName)
		end
	end
end

function SyncClient.applyScriptSource(scriptInst: LuaSourceContainer, newSource: string)
	local debugId = scriptInst:GetDebugId()
	SyncClient.LastSyncedSource[debugId] = newSource

	pcall(function()
		local scriptValue = scriptInst :: any
		scriptValue.Source = newSource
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

function SyncClient.retryPendingReferences()
	for index = #SyncClient.PendingReferences, 1, -1 do
		local pending = SyncClient.PendingReferences[index]
		if not pending.instance or not pending.instance.Parent then
			table.remove(SyncClient.PendingReferences, index)
		else
			local target = SyncClient.resolvePath(pending.path)
			if target then
				local instance = pending.instance
				SyncClient.beginIncomingApply(instance)
				pcall(function()
					local instVal = instance :: any
					instVal[pending.property] = target
					SyncClient.rememberExpectedProperty(instance, pending.property)
				end)
				SyncClient.endIncomingApply(instance)
				table.remove(SyncClient.PendingReferences, index)
			end
		end
	end
end

function SyncClient.stop()
	SyncClient.IsActive = false
	SyncClient.IsConnected = false
	SyncClient._listenersTrove:Clean()
	table.clear(SyncClient.InstanceTroves)
	table.clear(SyncClient.EchoLocks)
	table.clear(SyncClient.ExpectedProperties)
	table.clear(SyncClient.ExpectedAttributes)
	table.clear(SyncClient.ExpectedTags)
	table.clear(SyncClient.ApplyingIncoming)
	table.clear(SyncClient.ApplyingIncomingIds)
	table.clear(SyncClient.CachedPaths)
	table.clear(SyncClient.Buffer)
	table.clear(SyncClient.PendingReferences)
	table.clear(SyncClient.ObjectValues)
	SyncClient.log("[Rovue SyncClient] Tracking stopped and listeners cleaned.")
end

function SyncClient.destroy()
	SyncClient.stop()
	SyncClient._mainTrove:Clean()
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

--[[
	Creates one child instance, or returns nil when Roblox refuses the class.

	Services (`Workspace`, `Players`, `Lighting`, ...), `Terrain` and
	`StarterPlayerScripts` are not creatable: `Instance.new` throws for them, so
	an unguarded call spams the output once per path segment. Returning nil lets
	the caller skip the payload and report the path once instead.
]]
function SyncClient.createChild(parent: Instance, className: string, name: string, pathStr: string): Instance?
	local ok, created = pcall(Instance.new, className)
	if not ok or not created then
		local message = string.format(
			"[Rovue SyncClient] Cannot create a %s named '%s' at '%s'. Is that path inside the project's sync rules?",
			className,
			name,
			pathStr
		)
		warn(message)
		local network = SyncClient.Network
		if network and network.Warn then
			pcall(function()
				network:Warn(message)
			end)
		end
		return nil
	end

	created.Name = name
	created.Parent = parent
	return created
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
			local wanted = if i == #parts then className else "Folder"
			child = SyncClient.createChild(current, wanted, part, pathStr)
			if not child then
				-- The rest of this path would live under an instance that cannot
				-- exist, so drop the whole payload instead of retrying it.
				return nil
			end
		end
		current = child
	end

	return current
end

function SyncClient.collectSnapshot(syncRules: { any }?, syncRoots: boolean?): { any }
	local snapshot = {}
	local scopes: { Instance } = {}
	local shouldSyncRoots = if syncRoots ~= nil then syncRoots else SyncClient.SyncRoots

	if syncRules and #syncRules > 0 then
		for _, rule in ipairs(syncRules) do
			local target = rule.target or rule.roblox or ""
			local clean = string.gsub(target, "^game%.", "")
			clean = string.gsub(clean, "^DataModel%.", "")
			clean = string.gsub(clean, "^game/", "")
			clean = string.gsub(clean, "^DataModel/", "")
			clean = string.gsub(clean, "^/+", "")
			clean = string.gsub(clean, "/+$", "")

			-- Walk the rule's own target rather than the service that contains it:
			-- a project scoped to `game.Workspace.Rovue` must not pull all of
			-- `Workspace` (Terrain, Camera, every map part) onto disk. A target
			-- that does not exist yet contributes nothing, which is exactly what
			-- tells the diff that Studio still has to create it.
			if clean == "" or clean == "game" or clean == "DataModel" then
				table.insert(scopes, game)
			else
				local scope = SyncClient.resolvePath(clean)
				if scope then
					table.insert(scopes, scope)
				end
			end
		end
	else
		for _, serviceName in ipairs(DEFAULT_SERVICES) do
			local ok, service = pcall(function()
				return game:GetService(serviceName)
			end)
			if ok and service then
				table.insert(scopes, service)
			end
		end
	end

	local function processInstance(inst: Instance)
		if inst.Archivable == false or SyncClient.isInstanceIgnored(inst) then
			return
		end

		local pathStr = SyncClient.instanceKey(inst)
		local className = inst.ClassName
		local scriptContent = nil
		if inst:IsA("LuaSourceContainer") then
			pcall(function()
				local rawSource = (inst :: any).Source
				if rawSource and type(rawSource) == "string" then
					scriptContent = string.gsub(rawSource, "%z", "")
				end
			end)
		end

		local properties = Serializer.serializeAllProperties(inst)
		local attributes = nil
		local rawAttrs = inst:GetAttributes()
		if next(rawAttrs) ~= nil then
			attributes = {}
			for k, v in pairs(rawAttrs) do
				pcall(function()
					attributes[tostring(k)] = Serializer.serializeValue(v)
				end)
			end
		end

		local rawTags = CollectionService:GetTags(inst)
		local tags = if #rawTags > 0 then rawTags else nil

		local item = {
			path = pathStr,
			ClassName = className,
			Properties = if next(properties) ~= nil then properties else nil,
			Attributes = attributes,
			Tags = tags,
			ScriptContent = scriptContent,
		}

		local testOk, _ = pcall(function()
			local HttpService = game:GetService("HttpService")
			HttpService:JSONEncode(item)
		end)
		if not testOk then
			item.Properties = nil
			item.Attributes = nil
		end

		table.insert(snapshot, item)

		for _, child in ipairs(inst:GetChildren()) do
			processInstance(child)
		end
	end

	-- Overlapping rules (`src` plus a nested `src/ui`) must not send the same
	-- instance twice, so a scope nested inside an already walked one is skipped.
	local walkedScopes: { Instance } = {}
	for _, scope in ipairs(scopes) do
		local covered = false
		for _, walked in ipairs(walkedScopes) do
			if scope == walked or scope:IsDescendantOf(walked) then
				covered = true
				break
			end
		end
		if not covered then
			table.insert(walkedScopes, scope)
			if scope == game or shouldSyncRoots == false then
				-- `game` is not a syncable instance, and `syncRoots: false`
				-- mirrors only the contents of each scope.
				for _, child in ipairs(scope:GetChildren()) do
					processInstance(child)
				end
			else
				processInstance(scope)
			end
		end
	end

	return snapshot
end

return SyncClient
