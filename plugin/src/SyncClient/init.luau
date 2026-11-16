--!strict
--[[
	SyncClient
	Full WebSocket Core Sync Engine for Rovue with Trove, directional echo guards, and DataModel Listeners
--]]

local CollectionService = game:GetService("CollectionService")
local ScriptEditorService = game:GetService("ScriptEditorService")
local RunService = game:GetService("RunService")
local ChangeHistoryService = game:GetService("ChangeHistoryService")
local Serializer = require(script.Parent.Serializer)
local DefaultsProbe = require(script.Parent.DefaultsProbe)
local Packages = script.Parent.Packages
local Trove = require(Packages.Trove)

--[[
	Every instance the DataModel actually has, asked of the API instead of a
	hardcoded service list, so the plugin follows whatever Roblox adds or removes.
	Only used when the server sends no sync rules at all.
--]]
local function dataModelChildren(): { Instance }
	local children = {}
	local ok, result = pcall(function()
		return game:GetChildren()
	end)
	if ok and result then
		children = result
	end
	return children
end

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
-- Protected properties announced by the handshake, stored as
-- `{ [<Class>]: { [<Property>]: true } }`. The server already pre-expanded the
-- map over subclasses and limited it to serializable properties, so an exact
-- `ClassName` lookup is all a caller needs. Empty when an older server sends
-- none, which is the honest "nothing is protected".
SyncClient.ProtectedProperties = {} :: { [string]: { [string]: boolean } }
SyncClient.EchoLocks = {} :: { [string]: any }
SyncClient.ExpectedProperties = {} :: { [string]: any }
SyncClient.ExpectedAttributes = {} :: { [string]: any }
SyncClient.ExpectedTags = {} :: { [string]: any }
SyncClient.ApplyingIncoming = {} :: { [string]: number }
SyncClient.ApplyingIncomingIds = {} :: { [string]: number }
SyncClient.LastIncomingApply = {} :: { [string]: number }
SyncClient.PendingReferences = {} :: { any }
SyncClient.ObjectValues = {} :: { [Instance]: boolean }
SyncClient.InstanceTroves = {} :: { [Instance]: any }
SyncClient.CachedPaths = {} :: { [Instance]: string }
SyncClient.ServerOwnedPaths = {} :: { [string]: number }
SyncClient.LastSyncedSource = {} :: { [string]: string }
SyncClient.Buffer = {} :: { [string]: any }
-- Paths that already failed to materialize, so a replayed payload does not
-- print the same explanation again.
SyncClient.ReportedCreateFailures = {} :: { [string]: boolean }
-- Names that cannot be carried by the dot/slash path protocol, reported once.
SyncClient.ReportedUnrepresentableNames = {} :: { [string]: boolean }
-- Paths that two sibling instances share, reported once per capture.
SyncClient.ReportedDuplicatePaths = {} :: { [string]: boolean }
SyncClient.DebounceTime = 0.05
SyncClient.Network = nil :: any
SyncClient._mainTrove = Trove.new()
SyncClient._listenersTrove = SyncClient._mainTrove:Extend()

local ECHO_LOCK_SECONDS = 1

--[[
	Stores the handshake's `protectedProperties` map. The wire shape is
	`{ "<Class>": ["<Property>", ...] }`; it is normalized once here to a set per
	class so every omission gate is an O(1) lookup instead of a scan. A missing or
	malformed map (an older server) yields the empty map: nothing protected.
]]
function SyncClient.setProtectedProperties(raw: any)
	local map: { [string]: { [string]: boolean } } = {}
	if type(raw) == "table" then
		for className, properties in pairs(raw) do
			if type(className) == "string" and type(properties) == "table" then
				local set: { [string]: boolean } = {}
				for _, property in ipairs(properties) do
					if type(property) == "string" then
						set[property] = true
					end
				end
				if next(set) ~= nil then
					map[className] = set
				end
			end
		end
	end
	SyncClient.ProtectedProperties = map
end

--[[
	Whether the server protects `<Property>` on `<Class>`. A protected
	class+property is never omitted: its value is always written to disk and
	always sent, even when it happens to equal the class default.
]]
function SyncClient.isProtectedProperty(className: string, property: string): boolean
	local properties = SyncClient.ProtectedProperties[className]
	return properties ~= nil and properties[property] == true
end

--[[
	Drops the properties that only restate the engine.

	A value equal to what a brand-new instance of the class holds is not part of
	the project: a fresh instance already has it, so sending it would turn every
	file into a full property dump. The engine is the only authority on that
	value — Roblox publishes no property default at all — and `DefaultsProbe`
	reads it from the engine with the same serializer used here, which is what
	makes comparing the two meaningful.

	When the class default is unknown (an uncreatable class, a probe that failed)
	nothing is filtered: keeping a value is the safe direction. Values that
	serialize to a table compare by identity in Luau and therefore never match a
	default, which is the same safe direction.

	A property the server marked protected is never dropped either, even when it
	equals the default: that default is exactly the kind the server cannot
	vouch for, so the absent key is not a truthful "the engine already has it".
]]
local function withoutDefaults(className: string, properties: { [string]: any }): { [string]: any }
	local defaults = DefaultsProbe.defaults(className)
	if defaults == nil then
		return properties
	end

	local kept: { [string]: any } = {}
	for name, value in pairs(properties) do
		if SyncClient.isProtectedProperty(className, name) or defaults[name] == nil or defaults[name] ~= value then
			kept[name] = value
		end
	end
	return kept
end

--[[
	Informational output, opt-in. Verbosity comes from either side: the server
	handshake (`SyncClient.Verbose`) or the plugin's own "Verbose plugin logs"
	setting, which the panel pushes into the network client. One switch therefore
	quiets or unquiets every module of the plugin.

	Warnings and errors never go through here: they use `warn` directly, so they
	are reported even in a silent session.
]]
function SyncClient.log(...: any)
	local verbose = SyncClient.Verbose == true
	local network = SyncClient.Network
	if not verbose and network ~= nil then
		local ok, granted = pcall(function()
			return network:IsVerbose()
		end)
		verbose = ok and granted == true
	end
	if verbose then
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

--[[
	Records that the server owns an instance's lifecycle for the next
	`ECHO_LOCK_SECONDS`. Studio-side listeners that fire as a consequence of the
	server applying a change (DescendantAdded/Removing) consult this marker and
	skip re-queuing the very change the server just made, breaking the echo loop.
	The key is normalised through `pathKey` so a `GetFullName()` form and a
	payload path form resolve to the same entry.
]]
function SyncClient.markServerOwnedPath(pathOrInst: any)
	local pathStr = ""
	if typeof(pathOrInst) == "Instance" then
		pathStr = (pathOrInst :: Instance):GetFullName()
	else
		pathStr = tostring(pathOrInst)
	end
	SyncClient.ServerOwnedPaths[SyncClient.pathKey(pathStr)] = os.clock() + ECHO_LOCK_SECONDS
end

function SyncClient.isServerOwnedPath(pathStr: string): boolean
	local now = os.clock()
	for key, expiresAt in pairs(SyncClient.ServerOwnedPaths) do
		if expiresAt <= now then
			SyncClient.ServerOwnedPaths[key] = nil
		end
	end
	local entry = SyncClient.ServerOwnedPaths[SyncClient.pathKey(pathStr or "")]
	return entry ~= nil and entry > now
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
			-- Absent on an older server: reset to the empty map so a previous
			-- handshake's protected set can never linger into this session.
			SyncClient.setProtectedProperties(data.protectedProperties)
			SyncClient.Verbose = data.verbose == true
			SyncClient.log("[Rovue SyncClient] Handshake initialized! SyncMode:", SyncClient.SyncMode, "SyncRoots:", SyncClient.SyncRoots)
			SyncClient.setupListeners()
		else
			SyncClient.handleIncomingPayload(payload)
		end
	end)

	-- The handshake is the only place that raises IsConnected, so a dropped
	-- socket must be the place that lowers it. Without this, a socket that dies
	-- unexpectedly leaves IsConnected true, the flush loop keeps draining the
	-- buffer into a dead socket, and offline edits are silently lost. Only
	-- `connected` keeps the flag up; every other state tears it down, and the
	-- next handshake raises it again.
	SyncClient._mainTrove:Connect(networkClient.OnStateChanged, function(state: string)
		if state ~= "connected" then
			SyncClient.IsConnected = false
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
	table.clear(SyncClient.ServerOwnedPaths)
	table.clear(SyncClient.ExpectedProperties)
	table.clear(SyncClient.ExpectedAttributes)
	table.clear(SyncClient.ExpectedTags)
	table.clear(SyncClient.ApplyingIncoming)
	table.clear(SyncClient.ApplyingIncomingIds)
	table.clear(SyncClient.CachedPaths)
	-- Queued Studio->Disk edits are deliberately NOT cleared here: this runs on
	-- every handshake, including the one that follows a reconnect, and dropping
	-- the buffer would silently discard edits made before the socket dropped.
	-- The flush loop's own guards (instance still parented, live socket) decide
	-- which entries are still valid to send.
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
					-- An apply already in flight is suppressed by
					-- shouldIgnorePropertyChange above (it consults ApplyingIncoming).
					if SyncClient.shouldIgnorePropertyChange(scriptInst, "Source") then return end

					local debugId = scriptInst:GetDebugId()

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
			-- A move is seen from here as an addition as well. When the rename
			-- for it is already queued the whole instance travels with that, and
			-- writing it out again would describe the same instance twice.
			-- An instance the server just created is owned by the server for the
			-- echo window: its DescendantAdded is the echo of that creation, so
			-- do not re-queue it as a Studio-originated addition.
			if SyncClient.pendingRename(descendant) == nil
				and not SyncClient.isServerOwnedPath(SyncClient.CachedPaths[descendant] or descendant:GetFullName()) then
				SyncClient.queueInstanceChange(descendant, "ADD")
			end
		end
	end)

	SyncClient._listenersTrove:Connect(container.DescendantRemoving, function(descendant)
		if not SyncClient.IsActive then return end
		--[[
			This fires as soon as the instance stops being a descendant of the
			container — which includes being *moved* elsewhere, not only being
			deleted. Treating a move as a deletion reported a remove for the old
			path and unbound the instance, which disconnected the very listener
			that owns the move: the disk kept a full copy at the old path and the
			new path was only ever described by an addition.

			So the decision is deferred by one step and taken on the only honest
			signal there is: an instance that still has a parent was moved (the
			Parent listener reports the rename), and one without a parent is gone.
		]]
		task.defer(function()
			if not SyncClient.IsActive then return end
			if descendant.Parent ~= nil then return end

			local cachedPath = SyncClient.CachedPaths[descendant]
			local wasInScope = cachedPath ~= nil and SyncClient.isPathInSyncScope(cachedPath)
			if wasInScope then
				SyncClient.clearReferencesToInstance(descendant, false)
				-- An instance the server just removed is owned by the server for
				-- the echo window: the deferred removal is the echo of that
				-- deletion, so do not send it back. The instance is already gone
				-- by now, so the cached path is the only reliable key.
				if not SyncClient.isServerOwnedPath(cachedPath) then
					SyncClient.queueInstanceRemove(descendant)
				end
			end
			SyncClient.unbindInstance(descendant)
		end)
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
		-- An apply already in flight is suppressed by shouldIgnorePropertyChange
		-- below (it consults ApplyingIncoming).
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
		-- An apply already in flight is suppressed by shouldIgnoreAttributeChange
		-- below (it consults ApplyingIncoming).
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
					-- An apply already in flight is suppressed by
					-- shouldIgnoreTagsChange below (it consults ApplyingIncoming).
					if SyncClient.shouldIgnoreTagsChange(inst) then return end
					SyncClient.log("[Rovue SyncClient] Tag ADDED:", tagName, "to:", inst:GetFullName())
					SyncClient.queueTagsChange(inst)
				end
			end)

			SyncClient._listenersTrove:Connect(CollectionService:GetInstanceRemovedSignal(tagName), function(inst)
				if not SyncClient.IsActive or not SyncClient.IsConnected then return end
				if SyncClient.isInstanceInSyncScope(inst) then
					-- An apply already in flight is suppressed by
					-- shouldIgnoreTagsChange below (it consults ApplyingIncoming).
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

	for _, service in ipairs(dataModelChildren()) do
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
	-- A dot, slash or backslash in a name is indistinguishable from a path
	-- separator once the instance travels as a path string: `A/B` became a
	-- nested folder on disk and a Folder-plus-Part pair in Studio. Refusing the
	-- name (and saying why once) is the honest answer until the protocol can
	-- carry structured names.
	if string.find(inst.Name, "[./\\]") then
		if not SyncClient.ReportedUnrepresentableNames[inst.Name] then
			SyncClient.ReportedUnrepresentableNames[inst.Name] = true
			warn(string.format(
				"[Rovue SyncClient] Skipping '%s': an instance name cannot contain '.', '/' or '\\' because paths are dot-separated.",
				inst.Name
			))
		end
		return true
	end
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

	for _, service in ipairs(dataModelChildren()) do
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
	-- A family Rovue cannot write back (a unique id, a security bitset, a
	-- binary handle, path editing state) is session data, not project data.
	-- Sending it would put a string of the wrong type into meta.yaml.
	if not Serializer.isRoundTrippable(val) then return end

	local key = inst:GetDebugId()
	local item = SyncClient.Buffer[key] or {
		action = "UPDATE",
		instance = inst,
		properties = {},
		attributes = {},
		tags = nil,
		timestamp = os.clock(),
	}
	item.resetProperties = item.resetProperties or {}

	-- A value that came back to the class default is not a value to write: on
	-- disk an absent property means exactly that, so the file has to lose the key
	-- instead of restating what the engine already does. `Source` is left out of
	-- the comparison because it rides its own channel (the `init.luau` file).
	-- A protected property is left out too: its default is exactly the kind the
	-- server cannot vouch for, so it is always sent and never reset to default.
	local protected = SyncClient.isProtectedProperty(inst.ClassName, canonicalName)
	local defaults = if canonicalName == "Source" or protected then nil else DefaultsProbe.defaults(inst.ClassName)
	if defaults ~= nil and defaults[canonicalName] ~= nil and defaults[canonicalName] == Serializer.serializeValue(val) then
		item.properties[canonicalName] = nil
		item.resetProperties[canonicalName] = true
	else
		item.properties[canonicalName] = val
		item.resetProperties[canonicalName] = nil
	end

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
		-- Only what is not a default: the rest is what a fresh instance already
		-- holds, and the file would only repeat the engine.
		local meaningful = withoutDefaults(inst.ClassName, Serializer.serializeAllProperties(inst))
		local item = SyncClient.Buffer[key] or {
			action = "UPDATE",
			instance = inst,
			properties = {},
			attributes = {},
			tags = nil,
			timestamp = os.clock(),
		}
		for k, v in pairs(meaningful) do
			item.properties[k] = v
		end
		-- Attributes and tags set before `Parent` never fire `AttributeChanged`
		-- while the instance is in scope, so this first payload is the only
		-- chance to describe them. Without it, a part created with `Score` and
		-- `Label` already set reached disk with neither.
		local attributes = inst:GetAttributes()
		for name, value in pairs(attributes) do
			pcall(function()
				item.attributes[name] = Serializer.serializeAttribute(value)
			end)
		end
		local tags = CollectionService:GetTags(inst)
		if #tags > 0 then
			item.tags = tags
		end
		-- An addition is the first time the project sees this instance, so the
		-- whole instance travels: its class and properties, and for a script its
		-- content — `Source` is stripped from the property payload (it rides
		-- `UPDATE_SCRIPT`), and without it an instance that entered the project
		-- by being moved in would land on disk as an empty file.
		item.added = true
		if inst:IsA("LuaSourceContainer") then
			item.sourceChanged = true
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

--[[
	A move gets a buffer slot of its own.

	Studio reports a reparent in several ways at once — the parent change, plus
	the removal and the addition a reparent is — and they all arrive inside one
	debounce window. Kept in the instance's ordinary slot, the rename was
	overwritten by whichever event came last, so the move was reported as an
	update at the new path while the old directory stayed behind. Sharing nothing
	with the property slot means the three can never displace each other, in any
	order the engine chooses.
]]
function SyncClient.renameSlot(debugId: string): string
	return "rename:" .. debugId
end

function SyncClient.pendingRename(inst: Instance): any
	if not inst then return nil end
	return SyncClient.Buffer[SyncClient.renameSlot(inst:GetDebugId())]
end

function SyncClient.queueInstanceRename(inst: Instance, oldPath: string, newPath: string)
	if not inst then return end
	SyncClient.Buffer[SyncClient.renameSlot(inst:GetDebugId())] = {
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

				local resetProps = {}
				for propertyName, _ in pairs(item.resetProperties or {}) do
					if propertyName ~= "Source" then
						table.insert(resetProps, propertyName)
					end
				end

				local hasPropertyUpdate = next(serializedProps) ~= nil
					or next(serializedAttrs) ~= nil
					or #removedAttrs > 0
					or #resetProps > 0
					or item.tags ~= nil
				if hasPropertyUpdate or not sourceChanged or item.added == true then
					SyncClient.log("[Rovue SyncClient] Pushing UPDATE_PROPERTY for:", robloxPath)
					SyncClient.Network:Send("UPDATE_PROPERTY", {
						path = robloxPath,
						ClassName = inst.ClassName,
						Properties = serializedProps,
						ResetProperties = resetProps,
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

local function beginChangeHistoryRecording(): any
	local ok, token = pcall(function()
		if ChangeHistoryService and ChangeHistoryService.TryBeginRecording then
			return ChangeHistoryService:TryBeginRecording("Rovue sync")
		end
		return nil
	end)
	if ok then
		return token
	end
	return nil
end

local function finishChangeHistoryRecording(recording: any)
	if recording == nil then
		return
	end
	pcall(function()
		if ChangeHistoryService then
			ChangeHistoryService:FinishRecording(recording, Enum.FinishRecordingOperation.Commit)
		end
	end)
end

local function setChangeHistoryWaypointIfNeeded()
	if ChangeHistoryService and ChangeHistoryService.TryBeginRecording == nil then
		pcall(function()
			ChangeHistoryService:SetWaypoint("Rovue sync")
		end)
	end
end

function SyncClient.handleIncomingPayload(payload: any)
	if not payload or not payload.action or payload.source == "STUDIO" then
		return
	end

	local action = payload.action
	local data = payload.data
	if not data then return end

	-- TestRunner drives its own changes directly through the sync client; those
	-- are not part of a disk sync transaction and should not become undoable
	-- "Rovue sync" entries.
	local skipRecording = payload.source == "TEST_RUNNER" or data.testId ~= nil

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
			local recording = if not skipRecording then beginChangeHistoryRecording() else nil
			SyncClient.beginIncomingApply(instance)
			local ok, err = pcall(function()
				SyncClient.applyScriptSource(instance :: any, content)
				SyncClient.rememberExpectedProperty(instance, "Source")
			end)
			SyncClient.endIncomingApply(instance)
			if not skipRecording then
				finishChangeHistoryRecording(recording)
				setChangeHistoryWaypointIfNeeded()
			end
			if ok then
				SyncClient.log("[Rovue SyncClient] Updated script content for:", pathStr)
			else
				warn("[Rovue SyncClient] UPDATE_SCRIPT apply failed:", err)
			end
		end
	elseif action == "CREATE_INSTANCE" or action == "UPDATE_PROPERTY" then
		local pathStr = data.path
		local className = data.ClassName or "Folder"
		local properties = data.Properties or {}
		local propertyTypes = data.PropertyTypes or {}
		local attributes = data.Attributes or {}
		local tags = data.Tags or {}

		local instance = SyncClient.getOrCreatePath(
			pathStr,
			className,
			action == "CREATE_INSTANCE" and data.ClassName ~= nil
		)
		if instance then
			local recording = if not skipRecording then beginChangeHistoryRecording() else nil
			SyncClient.beginIncomingApply(instance)
			local ok, err = pcall(function()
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
			end)
			SyncClient.endIncomingApply(instance)
			if not skipRecording then
				finishChangeHistoryRecording(recording)
				setChangeHistoryWaypointIfNeeded()
			end
			if ok then
				SyncClient.retryPendingReferences()
				SyncClient.log("[Rovue SyncClient] Synced instance:", pathStr, "(" .. className .. ")")
			else
				warn("[Rovue SyncClient] CREATE_INSTANCE/UPDATE_PROPERTY apply failed:", err)
			end
		end
	elseif action == "REMOVE_INSTANCE" then
		local pathStr = data.path
		local instance = SyncClient.resolvePath(pathStr)
		if instance then
			local key = SyncClient.instanceKey(instance)
			local recording = if not skipRecording then beginChangeHistoryRecording() else nil
			SyncClient.beginIncomingApply(instance)
			-- Mark before destruction: GetFullName() is not reliable afterwards.
			-- The whole subtree is server-owned, so descendants are marked too,
			-- otherwise their deferred DescendantRemoving echoes would slip
			-- through.
			SyncClient.markServerOwnedPath(instance)
			for _, descendant in ipairs(instance:GetDescendants()) do
				SyncClient.markServerOwnedPath(descendant)
			end
			local ok, err = pcall(function()
				SyncClient.clearReferencesToInstance(instance, true)
				SyncClient.unbindInstance(instance)
				instance:Destroy()
			end)
			SyncClient.endIncomingApply(instance, key)
			if not skipRecording then
				finishChangeHistoryRecording(recording)
				setChangeHistoryWaypointIfNeeded()
			end
			if ok then
				SyncClient.log("[Rovue SyncClient] Successfully removed instance:", pathStr)
			else
				warn("[Rovue SyncClient] REMOVE_INSTANCE apply failed:", err)
			end
		else
			warn("[Rovue SyncClient] REMOVE_INSTANCE failed to resolve path:", pathStr)
		end
	elseif action == "RENAME_INSTANCE" then
		local pathStr = data.oldPath or data.path
		local newPath = data.newPath
		local newName = data.newName
		local instance = SyncClient.resolvePath(pathStr)
		if instance and (newName or newPath) then
			local key = SyncClient.instanceKey(instance)
			local recording = if not skipRecording then beginChangeHistoryRecording() else nil
			SyncClient.beginIncomingApply(instance)
			local ok, err = pcall(function()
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
				-- The move fires DescendantRemoving on the old parent and
				-- DescendantAdded on the new one; both are echoes of this rename.
				-- Mark the old path (still in pathStr) and the new path so the
				-- listeners skip re-queuing them.
				SyncClient.markServerOwnedPath(pathStr)
				SyncClient.markServerOwnedPath(instance)
			end)
			SyncClient.endIncomingApply(instance, key)
			if not skipRecording then
				finishChangeHistoryRecording(recording)
				setChangeHistoryWaypointIfNeeded()
			end
			if ok then
				SyncClient.log("[Rovue SyncClient] Moved/renamed instance to:", newPath or newName)
			else
				warn("[Rovue SyncClient] RENAME_INSTANCE apply failed:", err)
			end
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
	table.clear(SyncClient.ServerOwnedPaths)
	table.clear(SyncClient.ExpectedProperties)
	table.clear(SyncClient.ExpectedAttributes)
	table.clear(SyncClient.ExpectedTags)
	table.clear(SyncClient.ApplyingIncoming)
	table.clear(SyncClient.ApplyingIncomingIds)
	table.clear(SyncClient.CachedPaths)
	table.clear(SyncClient.Buffer)
	table.clear(SyncClient.PendingReferences)
	table.clear(SyncClient.ObjectValues)
	table.clear(SyncClient.ReportedCreateFailures)
	table.clear(SyncClient.ReportedUnrepresentableNames)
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

	-- The DataModel root may be spelled as the leading segment
	-- (`game.Workspace.X`, `DataModel.Workspace.X`). Only that segment is the
	-- root: a child literally named `game` — the Luau autocomplete fixture
	-- `CompletionItems/game` — is a real instance, and skipping it everywhere
	-- resolved the parent instead of the child.
	if parts[1] == "game" or parts[1] == "DataModel" then
		table.remove(parts, 1)
	end

	local current: Instance? = game

	for _, part in ipairs(parts) do
		if part == "" or part == "." then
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
	-- `Instance.new` is the API's own answer to "can this be created?". Roblox
	-- refuses services and other non-creatable classes by throwing, so the plugin
	-- never needs (or keeps) a list of names it must not try.
	local ok, created = pcall(Instance.new, className)
	if not ok or not created then
		-- Not a warning: a payload the plugin cannot materialize is skipped, and
		-- the server already reports paths outside the sync rules. Reporting it
		-- once per path in verbose mode keeps the Output clean while staying
		-- diagnosable.
		if not SyncClient.ReportedCreateFailures[pathStr] then
			SyncClient.ReportedCreateFailures[pathStr] = true
			SyncClient.log(string.format(
				"[Rovue SyncClient] Skipped '%s' (%s): not creatable from a plugin.",
				pathStr,
				className
			))
		end
		return nil
	end

	created.Name = name
	created.Parent = parent
	return created
end

--[[
	True when a path segment can be a DataModel name.

	Servers only ever send what a sync rule maps, so a segment holding a drive
	letter (`C:`), a Windows separator or a NUL means the payload carries a
	filesystem path. Roblox would happily create a Folder named `C:` and then the
	whole disk layout under it, so this is checked before anything is created:
	the server refuses to emit such a path, and the plugin refuses to build it.
	A colon further inside a name (legal on a case-sensitive filesystem) still
	syncs: only a drive prefix is a filesystem shape.
--]]
function SyncClient.isCreatableSegment(part: string): boolean
	if not part or part == "" or part == "." or part == ".." then
		return false
	end
	-- `C:`, `C:Users`, `c:\Users` — a drive prefix, i.e. a filesystem path.
	if string.match(part, "^%a:") then
		return false
	end
	if string.find(part, "\\", 1, true) then
		return false
	end
	if string.find(part, "/", 1, true) or string.find(part, "%z") then
		return false
	end
	return true
end

--[[
	Roblox cannot change an instance's `ClassName`. A disk `meta.yaml` that
	changes it describes a different instance, so the old one is swapped for one
	of the requested class instead of being silently reused (which left a Folder
	where a ModuleScript was asked for, or the reverse).

	The swap is limited to script classes. Everything else is either an engine
	container (`StarterPlayerScripts`) whose class the disk's default Folder does
	not get to override, or a class change a forced push resolves on the server.

	Children move across rather than being destroyed. They still belong to the
	project, and a single-file `meta.yaml` edit only names this one instance, so
	dropping its subtree would delete content the payload never mentioned.
]]
function SyncClient.replaceClass(instance: Instance, className: string): Instance?
	if instance == game or instance.ClassName == className then
		return instance
	end
	local parent = instance.Parent
	if not parent then
		return nil
	end
	-- A direct child of the DataModel is a service. Its class is the engine's,
	-- not the project's: a disk folder named after `ReplicatedStorage` is the
	-- rule container describing the service, never a request to replace it.
	if parent == game then
		return instance
	end
	local created, replacement = pcall(function()
		return Instance.new(className)
	end)
	if not created or replacement == nil then
		return nil
	end
	replacement = replacement :: Instance
	-- Only a script/container swap is safe to perform here. A nested engine
	-- container (`StarterPlayerScripts`, ...) that a hand-written disk folder
	-- describes as a `Folder` must keep the engine's class, or Studio loses it.
	if not instance:IsA("LuaSourceContainer") and not replacement:IsA("LuaSourceContainer") then
		replacement:Destroy()
		return instance
	end

	-- The swap fires DescendantAdded/Removing for the old and the new instance,
	-- plus a Parent change for every child. All of it is the server applying the
	-- payload, so none of it may travel back to disk as a Studio edit. The
	-- target path is known before the swap; the replacement will answer to the
	-- very same one.
	local targetPath = instance:GetFullName()
	SyncClient.markServerOwnedPath(targetPath)

	for _, child in ipairs(instance:GetChildren()) do
		child.Parent = replacement
	end
	replacement.Name = instance.Name
	for name, value in pairs(instance:GetAttributes()) do
		pcall(function()
			replacement:SetAttribute(name, value)
		end)
	end
	for _, tag in ipairs(CollectionService:GetTags(instance)) do
		pcall(function()
			CollectionService:AddTag(replacement, tag)
		end)
	end
	replacement.Parent = parent
	SyncClient.markServerOwnedPath(targetPath)
	instance:Destroy()
	return replacement
end

function SyncClient.getOrCreatePath(pathStr: string, className: string, replaceClass: boolean?): Instance?
	if not pathStr or pathStr == "" then
		return nil
	end
	local normalized = string.gsub(pathStr, "%.", "/")
	local parts = string.split(normalized, "/")

	-- Only the leading DataModel segment is the root. A child named `game`
	-- exists in real projects (the Luau autocomplete fixture does), and the
	-- loop used to skip it, which wrote each payload onto its parent instead of
	-- the instance the path named.
	if parts[1] == "game" or parts[1] == "DataModel" then
		table.remove(parts, 1)
	end

	local current: Instance = game

	for i, part in ipairs(parts) do
		if part == "" or part == "." then
			continue
		end
		if not SyncClient.isCreatableSegment(part) then
			-- A drive letter or a Windows separator means the payload carries a
			-- filesystem path (`Workspace/C:/Users/...`). Creating it used to
			-- rebuild the disk layout inside Studio, one Folder per path segment,
			-- so the whole payload is dropped instead of half-materialized.
			if not SyncClient.ReportedCreateFailures[pathStr] then
				SyncClient.ReportedCreateFailures[pathStr] = true
				SyncClient.log(string.format(
					"[Rovue SyncClient] Skipped '%s': '%s' is not an instance name.",
					pathStr,
					tostring(part)
				))
			end
			return nil
		end
		local child = current:FindFirstChild(part)
		if not child and current:IsA("ServiceProvider") then
			pcall(function()
				child = (current :: any):GetService(part)
			end)
		end
		if not child then
			if current == game then
				-- The DataModel only holds the services `GetService` knows and
				-- instances the place already has. Creating a child of `game`
				-- would scatter junk instances in Studio whenever a payload
				-- carries a path the project does not own, so let the API decide
				-- instead of trusting the path.
				SyncClient.log(
					"[Rovue SyncClient] Skipped path outside the DataModel's services:",
					pathStr
				)
				return nil
			end
			local wanted = if i == #parts then className else "Folder"
			-- Mark before parenting so the DescendantAdded echo guard (which fires
			-- synchronously inside createChild) sees this as server-owned.
			local childPath = if current == game then part else current:GetFullName() .. "." .. part
			SyncClient.markServerOwnedPath(childPath)
			child = SyncClient.createChild(current, wanted, part, pathStr)
			if not child then
				-- The rest of this path would live under an instance that cannot
				-- exist, so drop the whole payload instead of retrying it.
				return nil
			end
			-- Mark again now that the instance exists, using its real path.
			SyncClient.markServerOwnedPath(child)
		end
		current = child
	end

	-- The loop above only creates missing segments. An existing final instance
	-- keeps whatever class it had unless the payload explicitly says which class
	-- it describes, which is what a `CREATE_INSTANCE` does.
	if replaceClass and current ~= game and current.ClassName ~= className then
		local replaced = SyncClient.replaceClass(current, className)
		if not replaced then
			return nil
		end
		current = replaced
	end

	return current
end

function SyncClient.collectSnapshot(syncRules: { any }?, syncRoots: boolean?): ({ any }, { string })
	local snapshot = {}
	local scopes: { Instance } = {}
	local missing: { string } = {}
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
				else
					-- The target does not exist in Studio yet. A snapshot cannot
					-- see what is not there, so the diff then reports every
					-- instance of that rule as new. The caller says so: a first
					-- push must not look like a broken reconciliation.
					table.insert(missing, clean)
				end
			end
		end
	else
		for _, service in ipairs(dataModelChildren()) do
			if service then
				table.insert(scopes, service)
			end
		end
	end

	local seenPaths: { [string]: boolean } = {}
	local function processInstance(inst: Instance)
		-- `Archivable == false` is a property the project stores, not a sync
		-- opt-out. Skipping it here used to make a pull delete the instance's
		-- whole subtree while its `Archivable: false` value was still written by
		-- the incremental path, so a model could disappear just for using it.
		if SyncClient.isInstanceIgnored(inst) then
			return
		end

		local pathStr = SyncClient.instanceKey(inst)
		-- Roblox allows two siblings with one name; a folder on disk does not.
		-- Both would claim the same path and whichever arrived last would win
		-- silently, so the duplicate is reported instead of overwriting.
		if seenPaths[pathStr] then
			if not SyncClient.ReportedDuplicatePaths[pathStr] then
				SyncClient.ReportedDuplicatePaths[pathStr] = true
				warn(string.format(
					"[Rovue SyncClient] Skipping a second instance at '%s': disk can hold only one instance per path.",
					pathStr
				))
			end
			return
		end
		seenPaths[pathStr] = true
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

		-- Same rule as the incremental path: a property equal to the class default
		-- is not part of the project, so a snapshot never carries it either.
		local properties = withoutDefaults(className, Serializer.serializeAllProperties(inst))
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

	return snapshot, missing
end

return SyncClient
