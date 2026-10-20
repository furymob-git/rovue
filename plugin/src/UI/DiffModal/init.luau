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
-- Two text lines plus a hairline separator, on the 4px grid Studio uses.
local ROW_HEIGHT = 40
local GUTTER_WIDTH = 32
local CLASS_WIDTH = 96
-- Footer bookkeeping: two 12px insets (on the 4px grid) plus a 28px button land
-- FOOTER_HEIGHT at 52 exactly.
local BUTTON_HEIGHT = 28

export type DiffItem = {
	path: string,
	className: string?,
	diffType: "ADDED_IN_STUDIO" | "ADDED_ON_DISK" | "MODIFIED" | "DELETED",
	details: string?,
	studioSource: string?,
	diskSource: string?,
}

--[[
	One entry per kind of change. `marker` is the git-style glyph drawn in the
	left gutter and `text` is the Studio style guide color it is painted with:
	green (+), orange (~), red (-) — the three-way reading "created / changed /
	removed".

	The colors come from the theme's status tokens — `Success` (the Foundation
	green Studio itself uses), `Warning` (Studio's warning orange) and `Danger`
	(its error red) — so they follow the theme instead of being hardcoded here.
	The diff roles are deliberately *not* used: `DiffTextAddition` is the text
	colour of an added line, i.e. the same neutral as body text, and painting the
	`+` with it made the marker grey. The glyph alone carries the state: no
	colored bar, no tinted row, nothing else to read.

	Both additions share one green on purpose — `+` means "this side has it and
	the other will get it", and which side that is is already spelled out by the
	row's own detail line ("Only in Studio · pull will create it on disk").
--]]
local DIFF_KINDS: { [string]: { label: string, marker: string, text: string } } = {
	ADDED_IN_STUDIO = { label = "Studio only", marker = "+", text = "Success" },
	ADDED_ON_DISK = { label = "Disk only", marker = "+", text = "Success" },
	MODIFIED = { label = "Modified", marker = "~", text = "Warning" },
	DELETED = { label = "Removed", marker = "-", text = "Danger" },
}

-- Roblox paths all start with `game/`; showing it on every row wastes the
-- width that matters when a project tree is deep.
local function displayPath(path: string): string
	return (string.gsub(path or "", "^game/", ""))
end

-- The chips double as the legend for the gutter markers, so the marker is part
-- of the chip label ("+ Studio only (16)").
local FILTERS = {
	{ name = "all", label = "All" },
	{ name = "ADDED_IN_STUDIO", label = "Studio only", marker = "+" },
	{ name = "ADDED_ON_DISK", label = "Disk only", marker = "+" },
	{ name = "MODIFIED", label = "Modified", marker = "~" },
	{ name = "DELETED", label = "Removed", marker = "-" },
}

local function chipText(filter: any, count: number): string
	local text = if filter.marker then string.format("%s %s", filter.marker, filter.label) else filter.label
	return string.format("%s (%d)", text, count)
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

	-- The three bands stack themselves: header, list, footer. The list is the
	-- only one with a scale height, so it takes whatever the other two leave and
	-- the footer can never float over a row.
	local rootLayout = Instance.new("UIListLayout")
	rootLayout.FillDirection = Enum.FillDirection.Vertical
	rootLayout.SortOrder = Enum.SortOrder.LayoutOrder
	rootLayout.Padding = UDim.new(0, 0)
	rootLayout.Parent = root

	-- Header ----------------------------------------------------------------
	local header = Components.frame({
		parent = root,
		Name = "Header",
		Size = UDim2.new(1, 0, 0, HEADER_HEIGHT),
		LayoutOrder = 1,
	})
	Theme.bind(header, "BackgroundColor3", "Header")
	header.BackgroundTransparency = 0

	-- Every band of the window hangs off the same 12px gutter: the card rows
	-- put their marker at x=12, so the header and its filter row sit at 12 too —
	-- the title used to start at 14 and the filter row at 10, which read as two
	-- different left edges in one window.
	local title = Components.label({
		parent = header,
		Name = "Title",
		Position = UDim2.fromOffset(Components.INSET, 10),
		Size = UDim2.new(1, -24, 0, 20),
		Text = "",
		TextSize = Components.TYPE.title,
		weight = "bold",
		token = "HeaderText",
	})

	Components.label({
		parent = header,
		Name = "Subtitle",
		Position = UDim2.fromOffset(Components.INSET, 32),
		Size = UDim2.new(1, -24, 0, 14),
		Text = "Keep Studio writes Studio over disk; Keep Disk writes disk over Studio.",
		TextSize = Components.TYPE.caption,
		TextTruncate = Enum.TextTruncate.AtEnd,
		token = "SubText",
	})

	-- Filters and search share one row: the chips take what is left, the search
	-- box keeps a fixed width. That replaces the old `1, -168` coupling.
	local filterRow = Components.frame({
		parent = header,
		Name = "FilterRow",
		Position = UDim2.fromOffset(Components.INSET, 52),
		Size = UDim2.new(1, -24, 0, 24),
	})
	local filterLayout = Instance.new("UIListLayout")
	filterLayout.FillDirection = Enum.FillDirection.Horizontal
	filterLayout.SortOrder = Enum.SortOrder.LayoutOrder
	filterLayout.Padding = UDim.new(0, Components.SPACING)
	filterLayout.VerticalAlignment = Enum.VerticalAlignment.Center
	filterLayout.Parent = filterRow

	local searchWidth = 152
	local chipsHolder = Components.frame({
		parent = filterRow,
		Name = "Chips",
		Size = UDim2.new(1, -(searchWidth + Components.SPACING), 0, 24),
		ClipsDescendants = true,
	})

	local chips = Components.chipGroup({
		parent = chipsHolder,
		Size = UDim2.new(1, 0, 0, 24),
		onSelect = function(name: string)
			activeFilter = name
			refresh()
		end,
	})

	for index, filter in ipairs(FILTERS) do
		chips:add(filter.name, chipText(filter, 0), index)
	end

	local search = Components.input({
		parent = filterRow,
		Name = "Search",
		Size = UDim2.new(0, searchWidth, 0, 22),
		PlaceholderText = "Filter by path…",
		LayoutOrder = 2,
	})

	-- List ------------------------------------------------------------------
	local list
	list = Components.virtualList({
		parent = root,
		Name = "DiffList",
		LayoutOrder = 2,
		Size = UDim2.new(1, 0, 1, -(HEADER_HEIGHT + FOOTER_HEIGHT)),
		rowHeight = ROW_HEIGHT,
		-- No gap: rows are separated by their own hairline, so the list reads as
		-- one grid instead of a stack of floating cards.
		spacing = 0,
		count = 0,
		emptyText = "No difference matches the current filter.",
		render = function(row: Frame, index: number)
			local item = visible[index]
			if not item then
				return
			end
			local kind = DIFF_KINDS[item.diffType] or DIFF_KINDS.MODIFIED

			-- The change marker is the only colored element of the row: the glyph
			-- itself, in the kind's Studio color. It sits on the first text line so
			-- it reads as a colored bullet rather than as a margin rule.
			Components.label({
				parent = row,
				Name = "Marker",
				Position = UDim2.fromOffset(12, 3),
				Size = UDim2.new(0, 20, 0, 20),
				Text = kind.marker,
				TextSize = Components.TYPE.metric,
				TextXAlignment = Enum.TextXAlignment.Center,
				TextYAlignment = Enum.TextYAlignment.Center,
				weight = "bold",
				token = kind.text,
			})

			-- The path is the hero of the row; the class is a right-aligned column,
			-- the way Studio aligns columns in its own lists.
			Components.label({
				parent = row,
				Name = "Path",
				Position = UDim2.fromOffset(GUTTER_WIDTH, 4),
				Size = UDim2.new(1, -(GUTTER_WIDTH + CLASS_WIDTH + 22), 0, 18),
				Text = displayPath(item.path),
				TextSize = Components.TYPE.body,
				weight = "bold",
				TextTruncate = Enum.TextTruncate.AtEnd,
				token = "Text",
			})

			Components.label({
				parent = row,
				Name = "Class",
				Position = UDim2.new(1, -(CLASS_WIDTH + Components.INSET), 0, 4),
				Size = UDim2.new(0, CLASS_WIDTH, 0, 18),
				Text = item.className or "Instance",
				TextSize = Components.TYPE.caption,
				TextXAlignment = Enum.TextXAlignment.Right,
				TextTruncate = Enum.TextTruncate.AtEnd,
				token = "DimmedText",
			})

			Components.label({
				parent = row,
				Name = "Details",
				Position = UDim2.fromOffset(GUTTER_WIDTH, 22),
				Size = UDim2.new(1, -(GUTTER_WIDTH + Components.INSET), 0, 14),
				Text = item.details or "",
				TextSize = Components.TYPE.caption,
				TextTruncate = Enum.TextTruncate.AtEnd,
				token = "SubText",
			})

			Components.divider({
				parent = row,
				Name = "Separator",
				Position = UDim2.new(0, 0, 1, -1),
				Size = UDim2.new(1, 0, 0, 1),
			})
		end,
	})

	-- Footer ----------------------------------------------------------------
	-- Stacked by the root layout, not pinned to `1, -52`: the band cannot float
	-- over a row, and the cluster stays right-aligned at any window width.
	local footer = Components.frame({
		parent = root,
		Name = "Footer",
		Size = UDim2.new(1, 0, 0, FOOTER_HEIGHT),
		LayoutOrder = 3,
	})
	Theme.bind(footer, "BackgroundColor3", "Header")
	footer.BackgroundTransparency = 0
	Components.divider({ parent = footer, Position = UDim2.new(0, 0, 0, 0), Size = UDim2.new(1, 0, 0, 1) })

	Components.padding(footer, Components.INSET, Components.INSET, Components.INSET, Components.INSET)
	local footerLayout = Instance.new("UIListLayout")
	footerLayout.FillDirection = Enum.FillDirection.Horizontal
	footerLayout.SortOrder = Enum.SortOrder.LayoutOrder
	footerLayout.HorizontalAlignment = Enum.HorizontalAlignment.Right
	footerLayout.Padding = UDim.new(0, Components.SPACING)
	footerLayout.Parent = footer

	local cancelButton = Components.button({
		parent = footer,
		Name = "CancelButton",
		Size = UDim2.new(0, 76, 0, BUTTON_HEIGHT),
		Text = "Cancel",
		LayoutOrder = 1,
	})

	local keepStudioButton = Components.button({
		parent = footer,
		Name = "KeepStudioButton",
		Size = UDim2.new(0, 132, 0, BUTTON_HEIGHT),
		Text = "Keep Studio",
		variant = "dialog",
		LayoutOrder = 2,
	})

	local keepDiskButton = Components.button({
		parent = footer,
		Name = "KeepDiskButton",
		Size = UDim2.new(0, 124, 0, BUTTON_HEIGHT),
		Text = "Keep Disk",
		variant = "primary",
		LayoutOrder = 3,
	})

	-- Behaviour -------------------------------------------------------------

	-- Rows are grouped by kind and sorted inside a group, instead of arriving in
	-- whatever order the server walked the tree: removals first, then
	-- modifications, then additions (Studio-only before Disk-only, the order of
	-- the chips), alphabetical by path inside each group. Scanning 42 rows of
	-- one colour meant re-reading the same glyph when the list mixed kinds.
	local KIND_RANK: { [string]: number } = {
		DELETED = 1,
		MODIFIED = 2,
		ADDED_IN_STUDIO = 3,
		ADDED_ON_DISK = 4,
	}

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
		table.sort(visible, function(a: any, b: any): boolean
			local rankA = KIND_RANK[a.diffType] or 5
			local rankB = KIND_RANK[b.diffType] or 5
			if rankA ~= rankB then
				return rankA < rankB
			end
			return string.lower(a.path or "") < string.lower(b.path or "")
		end)
	end

	refresh = function()
		applyFilter()
		list:setCount(#visible)
		list:scrollTo(1)
		local shown = #visible
		local total = #diffItems
		if shown == total then
			title.Text = string.format("%d difference(s) found", total)
		else
			title.Text = string.format("Showing %d of %d difference(s)", shown, total)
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
			chips:setLabel(filter.name, chipText(filter, count))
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
