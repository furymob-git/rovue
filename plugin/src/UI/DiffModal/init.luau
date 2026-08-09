--!strict
local CoreGui = game:GetService("CoreGui")

local DiffModal = {}

export type DiffItem = {
	path: string,
	diffType: "ADDED" | "REMOVED" | "MODIFIED",
	details: string,
}

function DiffModal.show(diffItems: { DiffItem }, onChoice: (choice: "KEEP_DISK" | "KEEP_STUDIO") -> ())
	if #diffItems == 0 then
		onChoice("KEEP_DISK")
		return
	end

	local screenGui = Instance.new("ScreenGui")
	screenGui.Name = "RovueDiffModal"
	screenGui.ResetOnSpawn = false

	local overlay = Instance.new("Frame")
	overlay.Size = UDim2.new(1, 0, 1, 0)
	overlay.BackgroundColor3 = Color3.fromRGB(0, 0, 0)
	overlay.BackgroundTransparency = 0.5
	overlay.Parent = screenGui

	local dialog = Instance.new("Frame")
	dialog.Size = UDim2.new(0, 520, 0, 400)
	dialog.Position = UDim2.new(0.5, -260, 0.5, -200)
	dialog.BackgroundColor3 = Color3.fromRGB(24, 24, 28)
	dialog.BorderSizePixel = 0
	dialog.Parent = overlay

	local corner = Instance.new("UICorner")
	corner.CornerRadius = UDim.new(0, 8)
	corner.Parent = dialog

	local title = Instance.new("TextLabel")
	title.Size = UDim2.new(1, -20, 0, 40)
	title.Position = UDim2.new(0, 15, 0, 10)
	title.BackgroundTransparency = 1
	title.Font = Enum.Font.SourceSansBold
	title.TextSize = 18
	title.TextColor3 = Color3.fromRGB(255, 255, 255)
	title.TextXAlignment = Enum.TextXAlignment.Left
	title.Text = "Rovue: Sync Mismatch Detected"
	title.Parent = dialog

	local scroll = Instance.new("ScrollingFrame")
	scroll.Size = UDim2.new(1, -30, 1, -110)
	scroll.Position = UDim2.new(0, 15, 0, 55)
	scroll.BackgroundTransparency = 1
	scroll.CanvasSize = UDim2.new(0, 0, 0, 0)
	scroll.AutomaticCanvasSize = Enum.AutomaticSize.Y
	scroll.ScrollBarThickness = 6
	scroll.Parent = dialog

	local listLayout = Instance.new("UIListLayout")
	listLayout.SortOrder = Enum.SortOrder.LayoutOrder
	listLayout.Padding = UDim.new(0, 6)
	listLayout.Parent = scroll

	for _, item in ipairs(diffItems) do
		local row = Instance.new("Frame")
		row.Size = UDim2.new(1, -10, 0, 28)
		row.BackgroundColor3 = Color3.fromRGB(34, 34, 40)
		row.BorderSizePixel = 0
		row.Parent = scroll

		local rowCorner = Instance.new("UICorner")
		rowCorner.CornerRadius = UDim.new(0, 4)
		rowCorner.Parent = row

		local prefix = "+"
		local prefixColor = Color3.fromRGB(80, 220, 120)
		if item.diffType == "REMOVED" then
			prefix = "-"
			prefixColor = Color3.fromRGB(240, 80, 80)
		elseif item.diffType == "MODIFIED" then
			prefix = "~"
			prefixColor = Color3.fromRGB(240, 200, 80)
		end

		local tagLabel = Instance.new("TextLabel")
		tagLabel.Size = UDim2.new(0, 24, 1, 0)
		tagLabel.BackgroundTransparency = 1
		tagLabel.Font = Enum.Font.Code
		tagLabel.TextSize = 16
		tagLabel.TextColor3 = prefixColor
		tagLabel.Text = prefix
		tagLabel.Parent = row

		local pathLabel = Instance.new("TextLabel")
		pathLabel.Size = UDim2.new(1, -30, 1, 0)
		pathLabel.Position = UDim2.new(0, 24, 0, 0)
		pathLabel.BackgroundTransparency = 1
		pathLabel.Font = Enum.Font.SourceSans
		pathLabel.TextSize = 14
		pathLabel.TextColor3 = Color3.fromRGB(220, 220, 220)
		pathLabel.TextXAlignment = Enum.TextXAlignment.Left
		pathLabel.Text = item.path .. " (" .. item.details .. ")"
		pathLabel.Parent = row
	end

	local btnContainer = Instance.new("Frame")
	btnContainer.Size = UDim2.new(1, -30, 0, 40)
	btnContainer.Position = UDim2.new(0, 15, 1, -48)
	btnContainer.BackgroundTransparency = 1
	btnContainer.Parent = dialog

	local function createBtn(text: string, posX: number, width: number, color: Color3, choice: "KEEP_DISK" | "KEEP_STUDIO")
		local btn = Instance.new("TextButton")
		btn.Size = UDim2.new(0, width, 1, 0)
		btn.Position = UDim2.new(0, posX, 0, 0)
		btn.BackgroundColor3 = color
		btn.Font = Enum.Font.SourceSansBold
		btn.TextSize = 14
		btn.TextColor3 = Color3.fromRGB(255, 255, 255)
		btn.Text = text
		btn.Parent = btnContainer

		local bCorner = Instance.new("UICorner")
		bCorner.CornerRadius = UDim.new(0, 6)
		bCorner.Parent = btn

		btn.MouseButton1Click:Connect(function()
			screenGui:Destroy()
			onChoice(choice)
		end)
	end

	createBtn("Keep Local Disk (Overwrites Studio)", 0, 230, Color3.fromRGB(40, 140, 60), "KEEP_DISK")
	createBtn("Keep Studio (Overwrites Local Disk)", 245, 230, Color3.fromRGB(0, 130, 210), "KEEP_STUDIO")

	pcall(function()
		screenGui.Parent = CoreGui
	end)
end

return DiffModal
