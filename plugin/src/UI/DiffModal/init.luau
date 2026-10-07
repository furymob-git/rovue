--!strict
--[[
	DiffModal
	Studio-native reconciliation window.

	The difference list is virtualized: only the rows inside the visible window
	are instantiated, so a project with tens of thousands of differences opens
	instantly and scrolls smoothly. Differences can be filtered by kind and
	searched by path before choosing which side wins.
--]]

local Theme = require(script.Parent.Theme)
local Components = require(script.Parent.Components)

local DiffModal = {}

local WIDGET_ID = "RovueDiffWidget"
local HEADER_HEIGHT = 86
local FOOTER_HEIGHT = 52
local ROW_HEIGHT = 44

export type DiffItem = {
	path: string,
	className: string?,
	diffType: "ADDED_IN_STUDIO" | "ADDED_ON_DISK" | "MODIFIED" | "DELETED",
	details: string?,
	studioSource: string?,
	diskSource: string?,
}

local DIFF_KINDS: { [string]: { label: string, text: string, background: string } } = {
	ADDED_IN_STUDIO = { label = "Studio only", text = "Success", background = "SuccessBackground" },
	ADDED_ON_DISK = { label = "Disk only", text = "Info", background = "Surface" },
	MODIFIED = { label = "Modified", text = "Warning", background = "WarningBackground" },
	DELETED = { label = "Removed", text = "Danger", background = "DangerBackground" },
}

-- Roblox paths all start with `game/`; showing it on every row wastes the
-- width that matters when a project tree is deep.
local function displayPath(path: string): string
	return (string.gsub(path or "", "^game/", ""))
end

local FILTERS = {
	{ name = "all", label = "All" },
	{ name = "ADDED_IN_STUDIO", label = "Studio only" },
	{ name = "ADDED_ON_DISK", label = "Disk only" },
	{ name = "MODIFIED", label = "Modified" },
	{ name = "DELETED", label = "Removed" },
}

local currentWidget: DockWidgetPluginGui? = nil

function DiffModal.init(plugin: Plugin): DockWidgetPluginGui?
	if currentWidget then
		return currentWidget
	end

	local widgetInfo = DockWidgetPluginGuiInfo.new(
		Enum.InitialDockState.Float,
		false,
		false,
		720,
		480,
		520,
		320
	)

	local ok, widget = pcall(function()
		return plugin:CreateDockWidgetPluginGui(WIDGET_ID, widgetInfo)
	end)
	if ok and widget then
		widget.Title = "Rovue · Studio ↔ disk differences"
		widget.ZIndexBehavior = Enum.ZIndexBehavior.Sibling
		widget.Enabled = false
		currentWidget = widget
	end

	return currentWidget
end

function DiffModal.getOrCreateWidget(plugin: Plugin): DockWidgetPluginGui?
	return DiffModal.init(plugin)
end

--[[
	Shows the reconciliation window. `onChoice` receives KEEP_STUDIO (disk is
	overwritten with Studio), KEEP_DISK (Studio is overwritten with disk) or
	CANCEL.
]]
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
		warn("[Rovue DiffModal] Could not create the differences window")
		return
	end

	Components.clear(widget)
	widget.Enabled = true
	Theme.watch()

	local activeFilter = "all"
	local query = ""
	local visible: { DiffItem } = {}
	-- Declared before the widgets that call it, then bound to the real
	-- implementation once the list exists.
	local refresh = function() end

	local root = Components.frame({ parent = widget, Name = "Root", Size = UDim2.new(1, 0, 1, 0) })
	Theme.bind(root, "BackgroundColor3", "Window")
	root.BackgroundTransparency = 0

	-- Header ----------------------------------------------------------------
	local header = Components.frame({
		parent = root,
		Name = "Header",
		Size = UDim2.new(1, 0, 0, HEADER_HEIGHT),
	})
	Theme.bind(header, "BackgroundColor3", "Header")
	header.BackgroundTransparency = 0

	Components.label({
		parent = header,
		Name = "Title",
		Position = UDim2.new(0, 14, 0, 10),
		Size = UDim2.new(1, -28, 0, 20),
		Text = "Differences between Studio and disk",
		TextSize = 14,
		bold = true,
		token = "HeaderText",
	})

	local subtitle = Components.label({
		parent = header,
		Name = "Subtitle",
		Position = UDim2.new(0, 14, 0, 30),
		Size = UDim2.new(1, -28, 0, 14),
		Text = "",
		TextSize = 11,
		token = "SubText",
	})

	local chips = Components.chipGroup({
		parent = header,
		Position = UDim2.new(0, 10, 0, 52),
		Size = UDim2.new(1, -186, 0, 24),
		onSelect = function(name: string)
			activeFilter = name
			refresh()
		end,
	})

	for index, filter in ipairs(FILTERS) do
		chips:add(filter.name, filter.label, index)
	end

	local search = Components.input({
		parent = header,
		Name = "Search",
		Position = UDim2.new(1, -168, 0, 53),
		Size = UDim2.new(0, 152, 0, 22),
		PlaceholderText = "Filter by path…",
	})

	-- List ------------------------------------------------------------------
	local list
	list = Components.virtualList({
		parent = root,
		Name = "DiffList",
		Position = UDim2.new(0, 12, 0, HEADER_HEIGHT + 6),
		Size = UDim2.new(1, -24, 1, -(HEADER_HEIGHT + FOOTER_HEIGHT + 12)),
		rowHeight = ROW_HEIGHT,
		spacing = 2,
		count = 0,
		emptyText = "No difference matches the current filter.",
		render = function(row: Frame, index: number)
			local item = visible[index]
			if not item then
				return
			end
			local kind = DIFF_KINDS[item.diffType] or DIFF_KINDS.MODIFIED

			local accent = Components.frame({
				parent = row,
				Name = "Accent",
				Size = UDim2.new(0, 3, 1, 0),
				token = kind.text,
				transparency = 0,
			})
			Components.corner(accent, 2)

			Components.badge({
				parent = row,
				Name = "Kind",
				Position = UDim2.new(0, 10, 0, 4),
				Size = UDim2.new(0, 96, 0, 18),
				Text = kind.label,
				token = kind.text,
				backgroundToken = kind.background,
			})

			Components.label({
				parent = row,
				Name = "Path",
				Position = UDim2.new(0, 114, 0, 4),
				Size = UDim2.new(1, -124, 0, 18),
				Text = string.format("%s  (%s)", displayPath(item.path), item.className or "Instance"),
				TextSize = 13,
				bold = true,
				TextTruncate = Enum.TextTruncate.AtEnd,
				token = "DiffPath",
			})

			Components.label({
				parent = row,
				Name = "Details",
				Position = UDim2.new(0, 10, 0, 24),
				Size = UDim2.new(1, -20, 0, 14),
				Text = item.details or "",
				TextSize = 11,
				TextTruncate = Enum.TextTruncate.AtEnd,
				token = "SubText",
			})
		end,
	})

	-- Footer ----------------------------------------------------------------
	local footer = Components.frame({
		parent = root,
		Name = "Footer",
		Position = UDim2.new(0, 0, 1, -FOOTER_HEIGHT),
		Size = UDim2.new(1, 0, 0, FOOTER_HEIGHT),
	})
	Theme.bind(footer, "BackgroundColor3", "Header")
	footer.BackgroundTransparency = 0
	Components.divider({ parent = footer, Position = UDim2.new(0, 0, 0, 0), Size = UDim2.new(1, 0, 0, 1) })

	local cancelButton = Components.button({
		parent = footer,
		Name = "CancelButton",
		Position = UDim2.new(0, 12, 0, 11),
		Size = UDim2.new(0, 88, 0, 30),
		Text = "Cancel",
	})

	local keepStudioButton = Components.button({
		parent = footer,
		Name = "KeepStudioButton",
		Position = UDim2.new(1, -400, 0, 11),
		Size = UDim2.new(0, 192, 0, 30),
		Text = "Keep Studio (pull to disk)",
		variant = "dialog",
		textSize = 12,
	})

	local keepDiskButton = Components.button({
		parent = footer,
		Name = "KeepDiskButton",
		Position = UDim2.new(1, -200, 0, 11),
		Size = UDim2.new(0, 192, 0, 30),
		Text = "Keep Disk (push to Studio)",
		variant = "primary",
		textSize = 12,
	})

	-- Behaviour -------------------------------------------------------------

	local function applyFilter()
		table.clear(visible)
		local needle = string.lower(query)
		for _, item in ipairs(diffItems) do
			local matchesKind = activeFilter == "all" or item.diffType == activeFilter
			local matchesQuery = needle == ""
				or string.find(string.lower(item.path or ""), needle, 1, true) ~= nil
			if matchesKind and matchesQuery then
				table.insert(visible, item)
			end
		end
	end

	refresh = function()
		applyFilter()
		list:setCount(#visible)
		list:scrollTo(1)
		local shown = #visible
		local total = #diffItems
		if shown == total then
			subtitle.Text = string.format("%d difference(s) found. Choose which side wins.", total)
		else
			subtitle.Text = string.format("Showing %d of %d difference(s).", shown, total)
		end

		for _, filter in ipairs(FILTERS) do
			local count = 0
			if filter.name == "all" then
				count = total
			else
				for _, item in ipairs(diffItems) do
					if item.diffType == filter.name then
						count += 1
					end
				end
			end
			chips:setLabel(filter.name, string.format("%s (%d)", filter.label, count))
		end
	end

	chips:setActive("all")
	refresh()

	search:GetPropertyChangedSignal("Text"):Connect(function()
		query = search.Text
		refresh()
	end)

	local function closeWith(choice: "KEEP_STUDIO" | "KEEP_DISK" | "CANCEL")
		pcall(function()
			widget.Enabled = false
			Components.clear(widget)
		end)
		onChoice(choice)
	end

	cancelButton.MouseButton1Click:Connect(function()
		closeWith("CANCEL")
	end)
	keepStudioButton.MouseButton1Click:Connect(function()
		closeWith("KEEP_STUDIO")
	end)
	keepDiskButton.MouseButton1Click:Connect(function()
		closeWith("KEEP_DISK")
	end)
end

return DiffModal
