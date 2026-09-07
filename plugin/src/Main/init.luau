--!strict
--[[
	Main
	Rovue Studio Plugin Entry Point with Trove Unload Cleanup
--]]

local plugin = script:FindFirstAncestorWhichIsA("Plugin") or (plugin :: any)
if not plugin then
	return
end

local Packages = script.Parent.Packages
local Trove = require(Packages.Trove)
local mainTrove = Trove.new()

local Network = require(script.Parent.Network)
local SyncClient = require(script.Parent.SyncClient)
local StatusWidget = require(script.Parent.UI.StatusWidget)
local DiffModal = require(script.Parent.UI.DiffModal)
local TestRunner = require(script.Parent.TestRunner)

local toolbar = plugin:CreateToolbar("Rovue Sync")
local button = toolbar:CreateButton("Toggle Sync", "Enable or disable real-time filesystem sync", "rbxassetid://133731501997225")

local isConnected = false
local networkClient = Network.new("ws://127.0.0.1:7683")

networkClient:Log("[Rovue Plugin] Plugin initialized successfully!")

button.Click:Connect(function()
	networkClient:Log("[Rovue Plugin] Toggle Sync clicked! Current state:", isConnected)
	if isConnected then
		networkClient:Disconnect()
		SyncClient.stop()
		button:SetActive(false)
		isConnected = false
	else
		button:SetActive(true)
		isConnected = true
		networkClient:Connect()
	end
end)

mainTrove:Connect(networkClient.OnMessage, function(payload: any)
	if payload.action == "SYNC_HANDSHAKE" then
		networkClient:Log("[Rovue Plugin] Received SYNC_HANDSHAKE from server!")
		local data = payload.data or {}
		local targetPlaceId = tonumber(data.placeId) or 0
		if targetPlaceId ~= 0 and game.PlaceId ~= 0 and game.PlaceId ~= targetPlaceId then
			networkClient:Warn(string.format("[Rovue] Place ID mismatch! Configured: %d, Current: %d. Sync aborted to protect place.", targetPlaceId, game.PlaceId))
			networkClient:Disconnect()
			SyncClient.stop()
			button:SetActive(false)
			isConnected = false
			return
		end

		-- Automatically send initial snapshot to server for diff comparison
		local snapshot = SyncClient.collectSnapshot(data.sync, data.syncRoots)
		local CHUNK_SIZE = 200
		local totalChunks = math.max(1, math.ceil(#snapshot / CHUNK_SIZE))
		for i = 1, totalChunks do
			local chunk = {}
			local startIndex = (i - 1) * CHUNK_SIZE + 1
			local endIndex = math.min(i * CHUNK_SIZE, #snapshot)
			for j = startIndex, endIndex do
				table.insert(chunk, snapshot[j])
			end
			networkClient:Send("STUDIO_SNAPSHOT", {
				instances = chunk,
				chunkIndex = i,
				totalChunks = totalChunks,
			})
		end

	elseif payload.action == "REQUEST_SNAPSHOT" then
		local data = payload.data or {}
		local snapshot = SyncClient.collectSnapshot(data.sync, data.syncRoots)
		local CHUNK_SIZE = 200
		local totalChunks = math.max(1, math.ceil(#snapshot / CHUNK_SIZE))
		for i = 1, totalChunks do
			local chunk = {}
			local startIndex = (i - 1) * CHUNK_SIZE + 1
			local endIndex = math.min(i * CHUNK_SIZE, #snapshot)
			for j = startIndex, endIndex do
				table.insert(chunk, snapshot[j])
			end
			networkClient:Send("STUDIO_SNAPSHOT", {
				instances = chunk,
				chunkIndex = i,
				totalChunks = totalChunks,
			})
		end

	elseif payload.action == "SYNC_DIFF_REPORT" then
		local data = payload.data or {}
		local diffs = data.diffs or {}
		if #diffs > 0 then
			DiffModal.show(plugin, diffs, function(choice)
				if choice == "KEEP_STUDIO" then
					networkClient:Send("RECONCILE_CHOICE", { choice = "KEEP_STUDIO" })
				elseif choice == "KEEP_DISK" then
					networkClient:Send("RECONCILE_CHOICE", { choice = "KEEP_DISK" })
				end
			end)
		end
	end
end)

SyncClient.init(networkClient)
StatusWidget.init(plugin, networkClient)
DiffModal.init(plugin)
TestRunner.init(networkClient, SyncClient)

plugin.Unloading:Connect(function()
	networkClient:Disconnect()
	SyncClient.destroy()
	mainTrove:Clean()
	networkClient:Log("[Rovue Plugin] Plugin unloaded.")
end)
