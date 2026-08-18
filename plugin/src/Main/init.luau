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

networkClient:Log("[Rovue Plugin] 🚀 Plugin initialized successfully!")

button.Click:Connect(function()
	networkClient:Log("[Rovue Plugin] 🔘 Toggle Sync clicked! Current state:", isConnected)
	if isConnected then
		networkClient:Disconnect()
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
		networkClient:Log("[Rovue Plugin] 🤝 Received SYNC_HANDSHAKE from server!")
		local data = payload.data or {}
		local targetPlaceId = tonumber(data.placeId) or 0
		if targetPlaceId ~= 0 and game.PlaceId ~= 0 and game.PlaceId ~= targetPlaceId then
			networkClient:Warn(string.format("[Rovue] Place ID mismatch! Configured: %d, Current: %d. Sync aborted to protect place.", targetPlaceId, game.PlaceId))
			networkClient:Disconnect()
			button:SetActive(false)
			isConnected = false
			return
		end

		if data.diffs and #data.diffs > 0 then
			DiffModal.show(plugin, data.diffs, function(choice)
				if choice == "KEEP_STUDIO" then
					networkClient:Send("FORCE_OVERWRITE_DISK", {})
				else
					networkClient:Send("FORCE_OVERWRITE_STUDIO", {})
				end
			end)
		end
	end
end)

SyncClient.init(networkClient)
StatusWidget.init(plugin, networkClient)
TestRunner.init(networkClient, SyncClient)

plugin.Unloading:Connect(function()
	networkClient:Disconnect()
	SyncClient.stop()
	mainTrove:Clean()
	networkClient:Log("[Rovue Plugin] 🛑 Plugin unloaded.")
end)
