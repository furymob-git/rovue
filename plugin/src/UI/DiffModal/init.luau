--!strict
--[[
	DiffModal
	State-of-the-art Studio-Native DockWidget UI for Structural Differences & Reconciliation
--]]

local DiffModal = {}

export type DiffItem = {
	path: string,
	className: string,
	diffType: "ADDED_IN_STUDIO" | "ADDED_ON_DISK" | "MODIFIED" | "DELETED",
	details: string,
	studioSource: string?,
	diskSource: string?,
}

local function getStudioColors()
	local isDark = true
	pcall(function()
		local theme = settings().Studio.Theme
		isDark = theme:GetColor(Enum.StudioStyleGuideColor.MainBackground).R < 0.5
	end)

	if isDark then
		return {
			Background = Color3.fromRGB(30, 30, 30),
			CardBackground = Color3.fromRGB(40, 40, 40),
			CardBorder = Color3.fromRGB(55, 55, 55),
			Text = Color3.fromRGB(240, 240, 240),
			SubText = Color3.fromRGB(160, 160, 160),
			HeaderBg = Color3.fromRGB(24, 24, 24),
			AddedGreen = Color3.fromRGB(40, 180, 80),
			AddedGreenBg = Color3.fromRGB(20, 60, 30),
			ModifiedYellow = Color3.fromRGB(230, 180, 40),
			ModifiedYellowBg = Color3.fromRGB(70, 55, 15),
			DeletedRed = Color3.fromRGB(230, 70, 70),
			DeletedRedBg = Color3.fromRGB(70, 20, 20),
			PrimaryBtn = Color3.fromRGB(0, 122, 255),
			PrimaryBtnHover = Color3.fromRGB(30, 144, 255),
			SecondaryBtn = Color3.fromRGB(50, 50, 50),
			SecondaryBtnHover = Color3.fromRGB(65, 65, 65),
		}
	else
		return {
			Background = Color3.fromRGB(245, 245, 245),
			CardBackground = Color3.fromRGB(255, 255, 255),
			CardBorder = Color3.fromRGB(215, 215, 215),
			Text = Color3.fromRGB(30, 30, 30),
			SubText = Color3.fromRGB(110, 110, 110),
			HeaderBg = Color3.fromRGB(235, 235, 235),
			AddedGreen = Color3.fromRGB(30, 150, 60),
			AddedGreenBg = Color3.fromRGB(220, 250, 230),
			ModifiedYellow = Color3.fromRGB(180, 130, 10),
			ModifiedYellowBg = Color3.fromRGB(255, 245, 200),
			DeletedRed = Color3.fromRGB(200, 40, 40),
			DeletedRedBg = Color3.fromRGB(255, 220, 220),
			PrimaryBtn = Color3.fromRGB(0, 122, 255),
			PrimaryBtnHover = Color3.fromRGB(20, 100, 220),
			SecondaryBtn = Color3.fromRGB(230, 230, 230),
			SecondaryBtnHover = Color3.fromRGB(215, 215, 215),
		}
	end
end

local currentWidget: DockWidgetPluginGui? = nil

function DiffModal.init(plugin: Plugin): DockWidgetPluginGui?
	if currentWidget then
		return currentWidget
	end

	local widgetInfo = DockWidgetPluginGuiInfo.new(
		Enum.InitialDockState.Float,
		false,
		false,
		680,
		460,
		500,
		320
	)

	local ok, widget = pcall(function()
		return plugin:CreateDockWidgetPluginGui("RovueDiffWidget", widgetInfo)
	end)
	if ok and widget then
		widget.Title = "Rovue - Differences Between Studio & VS Code"
		widget.Enabled = false
		currentWidget = widget
		return widget
	end

	return currentWidget
end

function DiffModal.getOrCreateWidget(plugin: Plugin): DockWidgetPluginGui?
	return DiffModal.init(plugin)
end

function DiffModal.show(
	plugin: Plugin,
	diffItems: { DiffItem },
	onChoice: (choice: "KEEP_STUDIO" | "KEEP_DISK" | "CANCEL") -> ()
)
	if #diffItems == 0 then
		onChoice("KEEP_DISK")
		return
	end

	local widget = DiffModal.getOrCreateWidget(plugin)
	if not widget then
		warn("[Rovue DiffModal] Failed to get or create Diff widget")
		return
	end

	pcall(function()
		widget:ClearAllChildren()
	end)
	widget.Enabled = true

	local colors = getStudioColors()

	local root = Instance.new("Frame")
	root.Name = "Root"
	root.Size = UDim2.new(1, 0, 1, 0)
	root.BackgroundColor3 = colors.Background
	root.BorderSizePixel = 0
	root.Parent = widget

	-- Header
	local header = Instance.new("Frame")
	header.Name = "Header"
	header.Size = UDim2.new(1, 0, 0, 56)
	header.BackgroundColor3 = colors.HeaderBg
	header.BorderSizePixel = 0
	header.Parent = root

	local headerTitle = Instance.new("TextLabel")
	headerTitle.Name = "Title"
	headerTitle.Text = "Structural Differences Detected"
	headerTitle.Font = Enum.Font.GothamBold
	headerTitle.TextSize = 16
	headerTitle.TextColor3 = colors.Text
	headerTitle.TextXAlignment = Enum.TextXAlignment.Left
	headerTitle.Position = UDim2.new(0, 16, 0, 10)
	headerTitle.Size = UDim2.new(1, -32, 0, 20)
	headerTitle.BackgroundTransparency = 1
	headerTitle.Parent = header

	local headerSubtitle = Instance.new("TextLabel")
	headerSubtitle.Name = "Subtitle"
	headerSubtitle.Text = string.format("%d difference(s) between Roblox Studio and disk. Choose how you want to reconcile:", #diffItems)
	headerSubtitle.Font = Enum.Font.Gotham
	headerSubtitle.TextSize = 12
	headerSubtitle.TextColor3 = colors.SubText
	headerSubtitle.TextXAlignment = Enum.TextXAlignment.Left
	headerSubtitle.Position = UDim2.new(0, 16, 0, 32)
	headerSubtitle.Size = UDim2.new(1, -32, 0, 16)
	headerSubtitle.BackgroundTransparency = 1
	headerSubtitle.Parent = header

	-- Scroll list
	local scroll = Instance.new("ScrollingFrame")
	scroll.Name = "DiffList"
	scroll.Position = UDim2.new(0, 12, 0, 64)
	scroll.Size = UDim2.new(1, -24, 1, -128)
	scroll.BackgroundColor3 = colors.Background
	scroll.BorderSizePixel = 0
	scroll.ScrollBarThickness = 6
	scroll.CanvasSize = UDim2.new(0, 0, 0, #diffItems * 64)
	scroll.Parent = root

	local listLayout = Instance.new("UIListLayout")
	listLayout.Padding = UDim.new(0, 6)
	listLayout.SortOrder = Enum.SortOrder.LayoutOrder
	listLayout.Parent = scroll

	for index, item in ipairs(diffItems) do
		local card = Instance.new("Frame")
		card.Name = "DiffCard_" .. index
		card.Size = UDim2.new(1, -8, 0, 56)
		card.BackgroundColor3 = colors.CardBackground
		card.BorderSizePixel = 0
		card.LayoutOrder = index
		card.Parent = scroll

		local cardCorner = Instance.new("UICorner")
		cardCorner.CornerRadius = UDim.new(0, 6)
		cardCorner.Parent = card

		local cardStroke = Instance.new("UIStroke")
		cardStroke.Color = colors.CardBorder
		cardStroke.Thickness = 1
		cardStroke.Parent = card

		-- Badge
		local badge = Instance.new("Frame")
		badge.Name = "Badge"
		badge.Size = UDim2.new(0, 100, 0, 22)
		badge.Position = UDim2.new(0, 10, 0, 8)
		badge.BorderSizePixel = 0
		badge.Parent = card

		local badgeCorner = Instance.new("UICorner")
		badgeCorner.CornerRadius = UDim.new(0, 4)
		badgeCorner.Parent = badge

		local badgeLabel = Instance.new("TextLabel")
		badgeLabel.Size = UDim2.new(1, 0, 1, 0)
		badgeLabel.Font = Enum.Font.GothamBold
		badgeLabel.TextSize = 11
		badgeLabel.BackgroundTransparency = 1
		badgeLabel.Parent = badge

		if item.diffType == "ADDED_IN_STUDIO" then
			badge.BackgroundColor3 = colors.AddedGreenBg
			badgeLabel.TextColor3 = colors.AddedGreen
			badgeLabel.Text = "+ Studio Only"
		elseif item.diffType == "ADDED_ON_DISK" then
			badge.BackgroundColor3 = colors.AddedGreenBg
			badgeLabel.TextColor3 = colors.AddedGreen
			badgeLabel.Text = "+ Disk Only"
		elseif item.diffType == "MODIFIED" then
			badge.BackgroundColor3 = colors.ModifiedYellowBg
			badgeLabel.TextColor3 = colors.ModifiedYellow
			badgeLabel.Text = "~ Modified"
		else
			badge.BackgroundColor3 = colors.DeletedRedBg
			badgeLabel.TextColor3 = colors.DeletedRed
			badgeLabel.Text = "- Removed"
		end

		local pathLabel = Instance.new("TextLabel")
		pathLabel.Name = "Path"
		pathLabel.Text = item.path .. "  (" .. (item.className or "Instance") .. ")"
		pathLabel.Font = Enum.Font.GothamSemibold
		pathLabel.TextSize = 13
		pathLabel.TextColor3 = colors.Text
		pathLabel.TextXAlignment = Enum.TextXAlignment.Left
		pathLabel.Position = UDim2.new(0, 118, 0, 10)
		pathLabel.Size = UDim2.new(1, -128, 0, 18)
		pathLabel.BackgroundTransparency = 1
		pathLabel.Parent = card

		local detailLabel = Instance.new("TextLabel")
		detailLabel.Name = "Details"
		detailLabel.Text = item.details or ""
		detailLabel.Font = Enum.Font.Gotham
		detailLabel.TextSize = 11
		detailLabel.TextColor3 = colors.SubText
		detailLabel.TextXAlignment = Enum.TextXAlignment.Left
		detailLabel.Position = UDim2.new(0, 10, 0, 32)
		detailLabel.Size = UDim2.new(1, -20, 0, 16)
		detailLabel.BackgroundTransparency = 1
		detailLabel.Parent = card
	end

	-- Footer Actions
	local footer = Instance.new("Frame")
	footer.Name = "Footer"
	footer.Size = UDim2.new(1, 0, 0, 56)
	footer.Position = UDim2.new(0, 0, 1, -56)
	footer.BackgroundColor3 = colors.HeaderBg
	footer.BorderSizePixel = 0
	footer.Parent = root

	local function makeButton(name: string, text: string, bg: Color3, pos: UDim2, size: UDim2)
		local btn = Instance.new("TextButton")
		btn.Name = name
		btn.Text = text
		btn.Font = Enum.Font.GothamBold
		btn.TextSize = 12
		btn.TextColor3 = Color3.fromRGB(255, 255, 255)
		btn.BackgroundColor3 = bg
		btn.Position = pos
		btn.Size = size
		btn.BorderSizePixel = 0
		btn.AutoButtonColor = true
		btn.Parent = footer

		local corner = Instance.new("UICorner")
		corner.CornerRadius = UDim.new(0, 6)
		corner.Parent = btn
		return btn
	end

	local keepStudioBtn = makeButton(
		"KeepStudioBtn",
		"Keep Studio (Pull to Disk)",
		colors.AddedGreen,
		UDim2.new(1, -440, 0, 12),
		UDim2.new(0, 205, 0, 34)
	)

	local keepDiskBtn = makeButton(
		"KeepDiskBtn",
		"Keep Disk (Push to Studio)",
		colors.PrimaryBtn,
		UDim2.new(1, -225, 0, 12),
		UDim2.new(0, 205, 0, 34)
	)

	local function closeWith(choice: "KEEP_STUDIO" | "KEEP_DISK" | "CANCEL")
		pcall(function()
			widget.Enabled = false
			widget:ClearAllChildren()
		end)
		onChoice(choice)
	end

	keepStudioBtn.MouseButton1Click:Connect(function()
		closeWith("KEEP_STUDIO")
	end)

	keepDiskBtn.MouseButton1Click:Connect(function()
		closeWith("KEEP_DISK")
	end)
end

return DiffModal
