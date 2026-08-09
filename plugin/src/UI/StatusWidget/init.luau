--!strict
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

	local container = Instance.new("Frame")
	container.Size = UDim2.fromScale(1, 1)
	container.BackgroundColor3 = Color3.fromRGB(30, 30, 35)
	container.Parent = widget

	local statusLabel = Instance.new("TextLabel")
	statusLabel.Size = UDim2.new(1, -20, 0, 40)
	statusLabel.Position = UDim2.new(0, 10, 0, 10)
	statusLabel.Text = "Status: Disconnected"
	statusLabel.TextColor3 = Color3.fromRGB(220, 80, 80)
	statusLabel.TextSize = 16
	statusLabel.Font = Enum.Font.SourceSansBold
	statusLabel.BackgroundTransparency = 1
	statusLabel.Parent = container

	networkClient.OnMessage:Connect(function(payload: any)
		if payload.action == "SYNC_HANDSHAKE" then
			statusLabel.Text = "Status: Connected (" .. (payload.data.name or "Rovue") .. ")"
			statusLabel.TextColor3 = Color3.fromRGB(80, 220, 120)
		end
	end)
end

return StatusWidget
