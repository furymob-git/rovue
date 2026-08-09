--!strict
local plugin = script:FindFirstAncestorWhichIsA("Plugin") or plugin
if not plugin then
	return
end

local Network = require(script.Parent.Network)
local Applier = require(script.Parent.Applier)
local TestRunner = require(script.Parent.TestRunner)
local StatusWidget = require(script.Parent.UI.StatusWidget)

local toolbar = plugin:CreateToolbar("Rovue Sync")
local button = toolbar:CreateButton("Toggle Sync", "Enable or disable real-time filesystem sync", "rbxassetid://6031097225")

local isConnected = false
local networkClient = Network.new("http://127.0.0.1:7683")

button.Click:Connect(function()
	if isConnected then
		networkClient:Disconnect()
		button:SetActive(false)
		isConnected = false
	else
		networkClient:Connect()
		button:SetActive(true)
		isConnected = true
	end
end)

local DiffModal = require(script.Parent.UI.DiffModal)

networkClient.OnMessage:Connect(function(payload)
	if payload.action == "SYNC_HANDSHAKE" then
		local data = payload.data or {}
		local targetPlaceId = tonumber(data.placeId) or 0
		if targetPlaceId ~= 0 and game.PlaceId ~= 0 and game.PlaceId ~= targetPlaceId then
			warn(string.format("[Rovue] Place ID mismatch! Configured: %d, Current: %d. Sync aborted to protect place.", targetPlaceId, game.PlaceId))
			networkClient:Disconnect()
			button:SetActive(false)
			isConnected = false
			return
		end

		if data.diffs and #data.diffs > 0 then
			DiffModal.show(data.diffs, function(choice)
				if choice == "KEEP_STUDIO" then
					networkClient:Send("FORCE_OVERWRITE_DISK", {})
				else
					networkClient:Send("FORCE_OVERWRITE_STUDIO", {})
				end
			end)
		end
	end
	Applier.handlePayload(payload)
end)

Applier.OnLocalMutation:Connect(function(action, data)
	if isConnected then
		networkClient:Send(action, data)
	end
end)

TestRunner.init(networkClient)
StatusWidget.init(plugin, networkClient)
