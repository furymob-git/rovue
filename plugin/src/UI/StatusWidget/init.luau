--!strict
--[[
	StatusWidget
	Declarative Rovue UI Component for Plugin Sync Status
--]]

local StatusWidget = {}

function StatusWidget.init(plugin: Plugin, networkClient: any)
	local widgetInfo = DockWidgetPluginGuiInfo.new(
		Enum.InitialDockState.Right,
		false,
		false,
		300,
		200,
		200,
		150
	)

	local widget = plugin:CreateDockWidgetPluginGui("RovueStatusWidget", widgetInfo)
	widget.Title = "Rovue Sync Status"

	local containerTemplate = script:FindFirstChild("Container")
	if containerTemplate then
		local container = containerTemplate:Clone() :: Frame
		container.Parent = widget

		local statusLabel = container:FindFirstChild("StatusLabel") :: TextLabel?

		networkClient.OnMessage:Connect(function(payload: any)
			if payload.action == "SYNC_HANDSHAKE" and statusLabel then
				statusLabel.Text = "Status: Connected (" .. (payload.data.name or "Rovue") .. ")"
				statusLabel.TextColor3 = Color3.fromRGB(80, 220, 120)
			end
		end)
	end
end

return StatusWidget
