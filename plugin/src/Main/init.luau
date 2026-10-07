--!strict
--[[
	Main
	Rovue Studio plugin entry point.

	Owns the toolbar, the persisted settings and the sync session: it wires the
	network client, the sync engine, the dockable panel and the reconciliation
	window together, and tears everything down on unload.
--]]

local plugin = script:FindFirstAncestorWhichIsA("Plugin") or (plugin :: any)
if not plugin then
	return
end

local Packages = script.Parent.Packages
local Trove = require(Packages.Trove)
local mainTrove = Trove.new()

local Settings = require(script.Parent.Settings)
local Network = require(script.Parent.Network)
local SyncClient = require(script.Parent.SyncClient)
local Panel = require(script.Parent.UI.Panel)
local DiffModal = require(script.Parent.UI.DiffModal)
local TestRunner = require(script.Parent.TestRunner)

local TOOLBAR_ICON = "rbxassetid://133731501997225"
local SNAPSHOT_CHUNK_SIZE = 200

local settings = Settings.load(plugin)
local networkClient = Network.new(Settings.serverUrl(settings))
local panel
local isSyncActive = false
local toggleButton
local panelButton
local pushButton
local pullButton

--[[
	Streams the Studio instance tree to the server in chunks. Used both for the
	automatic snapshot after a handshake and for explicit pulls.
]]
local function sendSnapshot(data: any)
	local snapshot = SyncClient.collectSnapshot(data.sync, data.syncRoots)
	local totalChunks = math.max(1, math.ceil(#snapshot / SNAPSHOT_CHUNK_SIZE))

	for index = 1, totalChunks do
		local chunk = {}
		local first = (index - 1) * SNAPSHOT_CHUNK_SIZE + 1
		local last = math.min(index * SNAPSHOT_CHUNK_SIZE, #snapshot)
		for position = first, last do
			table.insert(chunk, snapshot[position])
		end
		networkClient:Send("STUDIO_SNAPSHOT", {
			instances = chunk,
			chunkIndex = index,
			totalChunks = totalChunks,
		})
	end

	panel.log("info", string.format("Sent %d instance(s) to the server", #snapshot))
end

local function startSync()
	if isSyncActive then
		return
	end
	isSyncActive = true
	toggleButton:SetActive(true)
	panel:setVisible(true)
	networkClient:Connect()
end

local function stopSync()
	if not isSyncActive then
		return
	end
	isSyncActive = false
	toggleButton:SetActive(false)
	networkClient:Disconnect()
	SyncClient.stop()
end

-- Toolbar ----------------------------------------------------------------
local toolbar = plugin:CreateToolbar("Rovue")
toggleButton = toolbar:CreateButton(
	"RovueToggleSync",
	"Start or stop the Rovue sync session",
	TOOLBAR_ICON,
	"Rovue Sync"
)
panelButton = toolbar:CreateButton(
	"RovuePanelButton",
	"Open the Rovue panel (status, actions, settings)",
	TOOLBAR_ICON,
	"Panel"
)
pushButton = toolbar:CreateButton(
	"RovuePushButton",
	"Push disk content to Roblox Studio",
	TOOLBAR_ICON,
	"Push"
)
pullButton = toolbar:CreateButton(
	"RovuePullButton",
	"Pull Roblox Studio content to disk",
	TOOLBAR_ICON,
	"Pull"
)

-- Panel ------------------------------------------------------------------

panel = Panel.new(plugin, networkClient, {
	connect = startSync,
	disconnect = stopSync,
	pushToStudio = function()
		networkClient:Send("FORCE_OVERWRITE_STUDIO", { choice = "KEEP_DISK" })
		panel.log("info", "Asked the server to push disk content into Studio…")
	end,
	pullToDisk = function()
		networkClient:Send("FORCE_OVERWRITE_DISK", { choice = "KEEP_STUDIO" })
		panel.log("info", "Asked the server to pull Studio content to disk…")
	end,
	settingsChanged = function(state)
		networkClient:SetVerbose(state.verbose)
		networkClient:SetUrl(Settings.serverUrl(state))
	end,
	visibilityChanged = function(visible: boolean)
		panelButton:SetActive(visible)
	end,
})

toggleButton.Click:Connect(function()
	if isSyncActive then
		stopSync()
	else
		startSync()
	end
end)

panelButton.Click:Connect(function()
	panel:setVisible(not panel:isVisible())
end)

pushButton.Click:Connect(function()
	if not networkClient:IsConnected() then
		panel:setVisible(true)
		panel.log("warning", "Not connected: press Connect before pushing.")
		return
	end
	networkClient:Send("FORCE_OVERWRITE_STUDIO", { choice = "KEEP_DISK" })
end)

pullButton.Click:Connect(function()
	if not networkClient:IsConnected() then
		panel:setVisible(true)
		panel.log("warning", "Not connected: press Connect before pulling.")
		return
	end
	networkClient:Send("FORCE_OVERWRITE_DISK", { choice = "KEEP_STUDIO" })
end)

-- Server messages ---------------------------------------------------------

mainTrove:Connect(networkClient.OnMessage, function(payload: any)
	if type(payload) ~= "table" or payload.action == nil then
		return
	end

	if payload.action == "SYNC_HANDSHAKE" then
		local data = payload.data or {}
		panel.setProject(data)
		networkClient:Log("[Rovue Plugin] Received SYNC_HANDSHAKE from server!")

		local targetPlaceId = tonumber(data.placeId) or 0
		if targetPlaceId ~= 0 and game.PlaceId ~= 0 and game.PlaceId ~= targetPlaceId then
			networkClient:Warn(string.format(
				"[Rovue] Place ID mismatch! Configured: %d, Current: %d. Sync aborted to protect place.",
				targetPlaceId,
				game.PlaceId
			))
			panel.log(
				"error",
				string.format(
					"Wrong place: rovue.yaml targets %d but this place is %d.",
					targetPlaceId,
					game.PlaceId
				)
			)
			stopSync()
			return
		end

		local serverVersion = tonumber(data.protocolVersion)
		if serverVersion ~= nil and serverVersion ~= Network.PROTOCOL_VERSION then
			networkClient:Warn(string.format(
				"[Rovue] Protocol mismatch! Server: %s, Plugin: %s. Sync aborted.",
				tostring(serverVersion),
				tostring(Network.PROTOCOL_VERSION)
			))
			panel.log(
				"error",
				string.format(
					"Protocol mismatch: server v%s, plugin v%s. Update the CLI or the plugin.",
					tostring(serverVersion),
					tostring(Network.PROTOCOL_VERSION)
				)
			)
			stopSync()
			return
		end

		panel.log(
			"success",
			string.format("Connected to %s (%s)", tostring(data.name or "Rovue"), tostring(data.syncMode or "?"))
		)

		-- Forced push/pull runs disable reconciliation, so Studio must not open
		-- the diff modal. `REQUEST_SNAPSHOT` still drives explicit pulls.
		if data.reconcile == false then
			return
		end

		sendSnapshot(data)
	elseif payload.action == "REQUEST_SNAPSHOT" then
		sendSnapshot(payload.data or {})
	elseif payload.action == "SYNC_DIFF_REPORT" then
		local data = payload.data or {}
		local diffs = data.diffs or {}
		if #diffs == 0 then
			return
		end
		panel.log("warning", string.format("%d difference(s) between Studio and disk", #diffs))
		DiffModal.show(plugin, diffs, function(choice)
			if choice == "KEEP_STUDIO" then
				panel.log("info", "Keeping Studio: disk will be overwritten")
				networkClient:Send("RECONCILE_CHOICE", { choice = "KEEP_STUDIO" })
			elseif choice == "KEEP_DISK" then
				panel.log("info", "Keeping disk: Studio will be overwritten")
				networkClient:Send("RECONCILE_CHOICE", { choice = "KEEP_DISK" })
			else
				panel.log("info", "Reconciliation cancelled")
			end
		end)
	elseif payload.action == "ACK" then
		local data = payload.data or {}
		local action = tostring(data.action or "")
		if action == "FORCE_OVERWRITE_STUDIO" or action == "FORCE_OVERWRITE_DISK" then
			if data.status == "success" then
				local count = tonumber(data.nodesCount or data.instancesCount) or 0
				panel.log("success", string.format("%s finished (%d item(s))", action, count))
			else
				panel.log("error", string.format("%s failed: %s", action, tostring(data.error or "unknown error")))
			end
		elseif data.status == "error" then
			panel.log("error", tostring(data.error or "The server reported an error"))
		end
	end
end)

-- Lifecycle --------------------------------------------------------------

SyncClient.init(networkClient)
DiffModal.init(plugin)
TestRunner.init(networkClient, SyncClient)

if settings.autoConnect then
	panel.log("info", "Auto-connecting (disable it in the panel settings)")
	startSync()
end

plugin.Unloading:Connect(function()
	networkClient:Disconnect()
	SyncClient.destroy()
	panel.destroy()
	mainTrove:Clean()
end)
