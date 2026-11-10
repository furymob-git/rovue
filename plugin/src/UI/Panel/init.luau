--!strict
--[[
	Panel
	The main Rovue window: connection state, one-click sync actions and the
	server settings. It docks like any other Studio window and is painted from
	Theme tokens, so it matches whichever Studio theme is active.

	Two views share one header. The main view answers "am I connected and what
	can I do right now": one raised card carries the state and the actions, a
	ledger under it reports what the session is, and the cog at the top right
	swaps the card for the settings view — the arrow that takes its place swaps
	back, so no form can ever push the action buttons out of a 340px window.

	Push and Pull are always enabled. Off session they are a one-shot promise:
	the click connects, runs the transfer and disconnects again, waiting as long
	as the server takes to come up. Main drives that flow; the panel only renders
	it through `panel.setActionState(action, phase)`:

		phase "idle"     label "Push"/"Pull"          button clickable
		phase "waiting"  connecting, transfer queued  button muted
		phase "acting"   transfer sent, awaiting ack  button muted
		(back to "idle"  when Main reports the outcome)

	While one action is in flight both buttons mute, so a second transfer can
	never queue behind an unclear state; the click the user already made is the
	one that runs.

	Connection events are printed to Studio's Output window instead of being
	rendered in a panel-side activity list: the dock stays small, and the log is
	still available where a developer already looks for diagnostics. The status
	line in the card summarizes those same events, it does not replace the log.
--]]

local Theme = require(script.Parent.Theme)
local Components = require(script.Parent.Components)
local Settings = require(script.Parent.Parent.Settings)

local Panel = {}

local WIDGET_ID = "RovuePanel"

local INSET = Components.INSET
local CARD_PADDING = Components.CARD_PADDING
local TITLE_LEFT = 12
-- The header no longer carries the server URL, so it only needs to fit the
-- title row (16 px text) and the icon buttons. `Components.HEADER_HEIGHT`
-- stays at 48 because `Components/init.luau` is out of scope for this task,
-- so we use a panel-local height and keep the change contained in this file.
local HEADER_HEIGHT = 36
-- Header icon buttons are drawn larger than the 24 px `Components.ICON_SIZE`
-- so the glyph (size - 8 = 20 px) reads as an icon next to the 16 px title
-- text rather than as a speck. The back arrow gets the same treatment.
local HEADER_ICON_SIZE = 28
-- Room kept clear on the right for the cog, and on the left for the back arrow.
local TITLE_GUTTER = HEADER_ICON_SIZE + 8
local ACTION_BUTTON_WIDTH = 68
-- Minimum width the Connect button needs to show "Connect" / "Disconnect" without
-- awkward truncation. "Disconnect" (9 chars) at 13px bold ≈ 72px; add 16px for
-- breathing room so the label never collapses to "…" inside the button itself.
local MIN_CONNECT_WIDTH = 88
-- Width reserved for the overflow affordance ("…") in the state row. Chosen as
-- a comfortable click target (24px) plus 8px horizontal padding on each side.
local OVERFLOW_AFFORDANCE_WIDTH = 40

-- Cross-fade removed: views are plain Frames now; switching is an instant Visible swap.

--[[
	The one-shot push/pull phases, mirrored by Main through `setActionState`.
	`idle` is the resting label; `waiting` is the click that reached the panel
	while the server was down; `acting` covers the transfer itself. The panel is
	the presentation: it never connects, never sends and never times out — that
	is Main's orchestration, and it also decides when a phase ends.
--]]
local ACTION_PHASES = { idle = true, waiting = true, acting = true }

local ACTION_LABEL = { push = "Push", pull = "Pull" }

-- 68px buttons: the busy wording has to fit where "Push" did. "Waiting…" is
-- shared because both transfers wait for the same thing.
local ACTION_BUSY_LABEL = {
	push = { waiting = "Waiting…", acting = "Pushing…" },
	pull = { waiting = "Waiting…", acting = "Pulling…" },
}

--[[
	Everything the connection state changes, in one place.

	The word is the message; the color only repeats it. `Success` is Studio's
	diff-addition green — the only "it worked" color the style guide offers — so
	it stays on the 6px mark and on the label, never on a fill.

	The idle line is the one sentence in the card that gives an order instead of
	reporting a fact: "Sync stopped" only described the absence of a session,
	where "Connect to start syncing" says what the reader can do about it — and
	the Connect button sitting right above it is the one that does it.
--]]
local STATE_META: { [string]: { label: string, token: string, line: string } } = {
	idle = {
		label = "Disconnected",
		token = "SubText",
		line = "Connect to start syncing",
	},
	connecting = { label = "Connecting…", token = "Warning", line = "" },
	connected = { label = "Connected", token = "BrightText", line = "" },
}

--[[
	Creates (or returns) the Rovue dock window and its contents.
	`handlers` may provide: connect, disconnect, pushToDisk, pullToStudio,
	settingsChanged, visibilityChanged.
	`opts` may provide: onOverflow (called when the narrow-mode "…" affordance is clicked).
]]
function Panel.new(plugin: Plugin, networkClient: any, handlers: any, opts: { onOverflow: (() -> ())? }?)
	local state = Settings.load(plugin)

	local widgetInfo = DockWidgetPluginGuiInfo.new(
		Enum.InitialDockState.Right,
		false,
		false,
		340,
		460,
		300,
		300
	)
	local widget = plugin:CreateDockWidgetPluginGui(WIDGET_ID, widgetInfo)
	widget.Title = "Rovue"
	widget.ZIndexBehavior = Enum.ZIndexBehavior.Sibling
	-- Visible on load so the sync state is discoverable; the user can close or
	-- re-open it from the toolbar.
	widget.Enabled = true

	local panel = {}
	panel.widget = widget
	panel.state = state

	local root = Components.frame({ parent = widget, Name = "Root", Size = UDim2.new(1, 0, 1, 0) })
	Theme.bind(root, "BackgroundColor3", "Window")
	root.BackgroundTransparency = 0

	-- Header -----------------------------------------------------------------
	local header = Components.frame({
		parent = root,
		Name = "Header",
		Size = UDim2.new(1, 0, 0, HEADER_HEIGHT),
	})
	Theme.bind(header, "BackgroundColor3", "Header")
	header.BackgroundTransparency = 0

	-- The title row holds the view's own title: "Rovue" in the main view,
	-- "Settings" in the settings view, never both. It is vertically centred in
	-- the header so the title and both icon buttons share one optical centre.
	local titleRow = Components.frame({
		parent = header,
		Name = "TitleRow",
		AnchorPoint = Vector2.new(0, 0.5),
		Position = UDim2.new(0, TITLE_LEFT, 0.5, 0),
		Size = UDim2.new(1, -(TITLE_LEFT + TITLE_GUTTER), 0, HEADER_ICON_SIZE),
		BackgroundTransparency = 1,
	})
	local titleLayout = Instance.new("UIListLayout")
	titleLayout.FillDirection = Enum.FillDirection.Horizontal
	titleLayout.HorizontalAlignment = Enum.HorizontalAlignment.Left
	titleLayout.VerticalAlignment = Enum.VerticalAlignment.Center
	titleLayout.Padding = UDim.new(0, Components.GAP_TIGHT)
	titleLayout.Parent = titleRow

	local titleLabel = Components.label({
		parent = titleRow,
		Name = "Title",
		Size = UDim2.new(0, 0, 0, Components.TYPE.title),
		Text = "Rovue",
		TextSize = Components.TYPE.title,
		weight = "bold",
		TextYAlignment = Enum.TextYAlignment.Center,
		TextTruncate = Enum.TextTruncate.AtEnd,
		token = "HeaderText",
		AutomaticSize = Enum.AutomaticSize.X,
	})

	local settingsLabel = Components.label({
		parent = titleRow,
		Name = "Settings",
		Size = UDim2.new(0, 0, 0, Components.TYPE.title),
		Text = "Settings",
		TextSize = Components.TYPE.title,
		weight = "bold",
		TextYAlignment = Enum.TextYAlignment.Center,
		TextTruncate = Enum.TextTruncate.AtEnd,
		token = "HeaderText",
		Visible = false,
		AutomaticSize = Enum.AutomaticSize.X,
	})

	-- The cog and the arrow share the top of the dock: the cog opens the
	-- settings view, the arrow closes it. Both are drawn from Frames, so neither
	-- depends on the font shipping a symbol. They sit at the same height as the
	-- title row so all four read as one centred row.
	local iconY = (HEADER_HEIGHT - HEADER_ICON_SIZE) / 2
	local settingsButton = Components.iconButton({
		parent = header,
		Name = "SettingsButton",
		kind = "gear",
		size = HEADER_ICON_SIZE,
		Position = UDim2.new(1, -HEADER_ICON_SIZE, 0, iconY),
	})
	local backButton = Components.iconButton({
		parent = header,
		Name = "BackButton",
		kind = "back",
		size = HEADER_ICON_SIZE,
		Position = UDim2.fromOffset(TITLE_LEFT, iconY),
	})
	backButton:setVisible(false)

	Components.divider({ parent = header, Position = UDim2.new(0, 0, 1, -1), Size = UDim2.new(1, 0, 0, 1) })

	-- Body -------------------------------------------------------------------
	local body = Components.frame({
		parent = root,
		Name = "Body",
		Position = UDim2.fromOffset(0, HEADER_HEIGHT),
		Size = UDim2.new(1, 0, 1, -HEADER_HEIGHT),
	})

	--[[
		A view is a plain Frame holding one scroller. Both views exist for the
		whole life of the dock and are never rebuilt, so switching cannot lose a
		half-typed address, a toggle or a scroll position. No CanvasGroup means
		text renders crisp (no rasterisation through a texture).
	--]]
	local function buildView(name: string)
		local frame = Components.frame({
			parent = body,
			Name = name,
			Size = UDim2.new(1, 0, 1, 0),
			BackgroundTransparency = 1,
		})

		local scroll = Instance.new("ScrollingFrame")
		scroll.Name = "Scroll"
		scroll.Size = UDim2.new(1, 0, 1, 0)
		scroll.BackgroundTransparency = 1
		scroll.BorderSizePixel = 0
		scroll.ScrollBarThickness = 6
		scroll.AutomaticCanvasSize = Enum.AutomaticSize.Y
		scroll.CanvasSize = UDim2.new(0, 0, 0, 0)
		scroll.ElasticBehavior = Enum.ElasticBehavior.Never
		scroll.Parent = frame
		Theme.bind(scroll, "ScrollBarImageColor3", "ScrollBar")
		Components.padding(scroll, INSET, INSET, INSET, INSET)

		local layout = Instance.new("UIListLayout")
		layout.FillDirection = Enum.FillDirection.Vertical
		layout.SortOrder = Enum.SortOrder.LayoutOrder
		layout.Padding = UDim.new(0, Components.GAP_SECTION)
		layout.Parent = scroll

		local view = { frame = frame, scroll = scroll, order = 0 }
		view.nextOrder = function(): number
			view.order += 1
			return view.order
		end
		return view
	end

	--[[
		A card whose padding lives one level below its surface, so the 2px state
		strip can sit flush against the rounded top edge instead of 12px inside
		it. Everything inside the content box is stacked by a UIListLayout, which
		is what lets the settings error grow to two lines without pushing its
		neighbors by hand.
	--]]
	local function buildCard(parent: Instance, name: string, layoutOrder: number, topPadding: number?)
		local card = Components.panel({
			parent = parent,
			Name = name,
			Size = UDim2.new(1, 0, 0, 0),
			AutomaticSize = Enum.AutomaticSize.Y,
			LayoutOrder = layoutOrder,
		})

		local content = Components.frame({
			parent = card,
			Name = "Content",
			Size = UDim2.new(1, 0, 0, 0),
			AutomaticSize = Enum.AutomaticSize.Y,
		})
		Components.padding(
			content,
			topPadding or CARD_PADDING,
			CARD_PADDING,
			CARD_PADDING,
			CARD_PADDING
		)

		local layout = Instance.new("UIListLayout")
		layout.FillDirection = Enum.FillDirection.Vertical
		layout.SortOrder = Enum.SortOrder.LayoutOrder
		layout.Padding = UDim.new(0, Components.SPACING)
		layout.Parent = content

		return card, content
	end

	--== Main view ============================================================

	local main = buildView("MainView")
	main.frame.Visible = true

	local card, cardContent = buildCard(main.scroll, "ConnectionCard", main.nextOrder(), 14)

	-- 2px strip in the connection color: the state stays readable even when the
	-- dock is scrolled.
	local stateRule = Components.frame({
		parent = card,
		Name = "StateRule",
		Size = UDim2.new(1, 0, 0, 2),
		Position = UDim2.fromOffset(0, 0),
	})
	stateRule.BackgroundTransparency = 0
	local stateRuleBinding = Theme.bind(stateRule, "BackgroundColor3", "DimmedText")

	local stateRow = Components.frame({
		parent = cardContent,
		Name = "StateRow",
		Size = UDim2.new(1, 0, 0, 20),
	})

	local stateMark = Components.stateMark({
		parent = stateRow,
		Name = "Mark",
		Position = UDim2.fromOffset(0, 6),
	})

	-- State label takes all remaining width after the mark (15px) and the
	-- overflow affordance slot (OVERFLOW_AFFORDANCE_WIDTH + 8px gap).
	local stateLabel = Components.label({
		parent = stateRow,
		Name = "StateLabel",
		Position = UDim2.fromOffset(15, 0),
		Size = UDim2.new(1, -(15 + OVERFLOW_AFFORDANCE_WIDTH + 8), 0, 20),
		Text = "Disconnected",
		TextSize = Components.TYPE.metric,
		weight = "bold",
		TextYAlignment = Enum.TextYAlignment.Center,
		TextTruncate = Enum.TextTruncate.AtEnd,
		token = "SubText",
	})
	local stateLabelBinding = Theme.bind(stateLabel, "TextColor3", "SubText")

	-- No hairline between the state row and the actions, and no legend under
	-- them: the row reads cleanly on its own, and the connection sentence stays
	-- the one line that changes.
	local actions = Components.frame({
		parent = cardContent,
		Name = "Actions",
		Size = UDim2.new(1, 0, 0, Components.CONTROL_HEIGHT),
	})
	local actionLayout = Instance.new("UIListLayout")
	actionLayout.FillDirection = Enum.FillDirection.Horizontal
	actionLayout.SortOrder = Enum.SortOrder.LayoutOrder
	actionLayout.Padding = UDim.new(0, Components.SPACING)
	actionLayout.Parent = actions

	local connectButton = Components.button({
		parent = actions,
		Name = "ConnectButton",
		Size = UDim2.new(1, 0, 1, 0),
		Text = "Connect",
		variant = "primary",
		LayoutOrder = 1,
	})

	--[[
		Always enabled, on or off session: off session the click is the one-shot
		promise (connect, transfer, disconnect) and the wording during it comes
		from `panel.setActionState`. `setMuted` keeps them looking live while a
		transfer is queued, so the row never shows a dead gray pair.
	--]]
	local pushButton = Components.button({
		parent = actions,
		Name = "PushButton",
		Size = UDim2.new(0, ACTION_BUTTON_WIDTH, 1, 0),
		Text = "Push",
		LayoutOrder = 2,
	})

	local pullButton = Components.button({
		parent = actions,
		Name = "PullButton",
		Size = UDim2.new(0, ACTION_BUTTON_WIDTH, 1, 0),
		Text = "Pull",
		LayoutOrder = 3,
	})

	--[[
		Width adaptivity for the actions row.
		Wide (>= threshold): Connect (flex) + Push + Pull visible. Overflow affordance hidden.
		Narrow (< threshold): Push/Pull hidden, Connect takes full row, overflow affordance visible.
		Threshold = 2 * ACTION_BUTTON_WIDTH + 2 * SPACING + MIN_CONNECT_WIDTH = 240px.
	]]
	local ACTIONS_THRESHOLD = 2 * ACTION_BUTTON_WIDTH + 2 * Components.SPACING + MIN_CONNECT_WIDTH

	-- Overflow affordance ("…") — a compact square hit target (24×24) vertically centred
	-- in the state row, with a centred glyph. At rest: DimmedText glyph on transparent
	-- background. On hover: SubText glyph + RowHover plate (rounded, Components.RADIUS = 4).
	-- The plate makes it read as a button without competing with the state label.
	local overflowFrame = Components.frame({
		parent = stateRow,
		Name = "OverflowFrame",
		Position = UDim2.new(1, -OVERFLOW_AFFORDANCE_WIDTH, 0, -2),
		Size = UDim2.fromOffset(OVERFLOW_AFFORDANCE_WIDTH, 24),
		BackgroundTransparency = 1,
	})
	Components.corner(overflowFrame, Components.RADIUS)

	local overflowGlyph = Components.label({
		parent = overflowFrame,
		Name = "OverflowGlyph",
		AnchorPoint = Vector2.new(1, 0),
		AutomaticSize = Enum.AutomaticSize.X,
		Position = UDim2.fromScale(1, 0),
		Size = UDim2.fromScale(0, 1),
		Font = Enum.Font.FredokaOne,
		TextColor3 = Color3.new(106, 111, 129),
		Text = "···",
		TextSize = 16,
		TextXAlignment = Enum.TextXAlignment.Center,
		TextYAlignment = Enum.TextYAlignment.Center,
		token = "DimmedText",
	})
	overflowGlyph.ZIndex = overflowFrame.ZIndex + 1
	-- `Components.label` hands back the label, not its theme binding: the hover
	-- swap needs the binding itself, so make one here rather than calling
	-- `setToken` on a TextLabel.
	local glyphBinding = Theme.bind(overflowGlyph, "TextColor3", "DimmedText")

	local overflowButton = Instance.new("TextButton")
	overflowButton.Name = "OverflowButton"
	overflowButton.AnchorPoint = Vector2.new(1, 0)
	overflowButton.AutomaticSize = Enum.AutomaticSize.X
	overflowButton.BackgroundTransparency = 1
	overflowButton.BorderSizePixel = 0
	overflowButton.Text = ""
	overflowButton.Size = UDim2.new(0, 9, 1, 0)
	overflowButton.Position = UDim2.fromScale(1, 0)
	overflowButton.ZIndex = overflowFrame.ZIndex + 2
	overflowButton.Parent = overflowFrame
	overflowButton.AutoButtonColor = false
	overflowButton.MouseButton1Click:Connect(function()
		if opts and opts.onOverflow then
			opts.onOverflow()
		end
	end)

	-- Hover plate: a rounded RowHover background that appears on hover, making the
	-- affordance read as a deliberate button. The glyph shifts DimmedText → SubText.
	local hoverPlate, hoverPlateBinding = Components.panel({
		parent = overflowFrame,
		Name = "HoverPlate",
		Size = UDim2.fromScale(1, 1),
		token = "RowHover",
		border = false,
	})
	hoverPlate.Visible = false
	-- Same ZIndex as the frame, and created after it, so the plate paints over the
	-- frame's background but under the glyph and the button. Above the button it
	-- would steal the hover and make the affordance flicker.
	hoverPlate.ZIndex = overflowFrame.ZIndex
	Components.corner(hoverPlate, Components.RADIUS)

	overflowButton.MouseEnter:Connect(function()
		hoverPlate.Visible = true
		hoverPlateBinding:setState("Hover")
		glyphBinding:setToken("SubText")
	end)
	overflowButton.MouseLeave:Connect(function()
		hoverPlate.Visible = false
		hoverPlateBinding:setState("Default")
		glyphBinding:setToken("DimmedText")
	end)

	local function updateActionsLayout()
		local width = actions.AbsoluteSize.X
		-- Guard against first layout pass where AbsoluteSize can be 0.
		if width == 0 then
			return
		end
		local isNarrow = width < ACTIONS_THRESHOLD

		pushButton.Visible = not isNarrow
		pullButton.Visible = not isNarrow

		if isNarrow then
			-- Narrow: Connect takes the full row.
			connectButton.Size = UDim2.new(1, 0, 1, 0)
		else
			-- Wide: Connect flexes to leave exactly 2*ACTION_BUTTON_WIDTH + 2*SPACING for Push+Pull.
			local pushPullWidth = 2 * ACTION_BUTTON_WIDTH + 2 * Components.SPACING
			connectButton.Size = UDim2.new(1, -pushPullWidth, 1, 0)
		end
		-- The menu is never conditional: the state row's right-hand slot carries
		-- the affordance in both widths, and only Push/Pull come and go.
		overflowFrame.Visible = true
		overflowButton.Visible = true
	end

	-- Observe real width changes
	actions:GetPropertyChangedSignal("AbsoluteSize"):Connect(updateActionsLayout)
	-- Initial evaluation (AbsoluteSize may be 0 until layout passes)
	task.defer(updateActionsLayout)

	local statusLine = Components.statusLine({
		parent = cardContent,
		Name = "StatusLine",
		Text = "Connect to start syncing",
	})

	--[[
		Session, written as a ledger: Project / Mode / Conflicts on three hairline
		rows, key left and value right. The label-above-value stacks this replaces
		read as three cramped paragraphs — which is what the review flagged as
		messy — and the report gave the block its name back. What the handshake
		reports once — place id, sync roots, protocol — stays in the settings view.
	--]]
	local sessionLedger = Components.ledger({
		parent = main.scroll,
		Name = "SessionLedger",
		LayoutOrder = main.nextOrder(),
	})

	local projectValue = sessionLedger:add("Project", "Project", "BrightText")
	local modeValue = sessionLedger:add("Mode", "Mode")
	local conflictsValue = sessionLedger:add("Conflicts", "Conflicts")

	--== Settings view ========================================================

	local settings = buildView("SettingsView")
	settings.frame.Visible = false

	-- Declared before the header so the closure below can call it later.
	local restoreDefaults: () -> () = function() end

	Components.sectionHeader({
		parent = settings.scroll,
		Name = "ServerHeader",
		Text = "Server",
		LayoutOrder = settings.nextOrder(),
		actionText = "Restore defaults",
		onAction = function()
			restoreDefaults()
		end,
	})

	local serverCard, serverContent = buildCard(settings.scroll, "ServerCard", settings.nextOrder())

	Components.label({
		parent = serverContent,
		Name = "CurrentServerLabel",
		Size = UDim2.new(1, 0, 0, 13),
		Text = "Current server",
		TextSize = Components.TYPE.caption,
		LineHeight = 13,
		token = "SubText",
	})

	local serverValue = Components.label({
		parent = serverContent,
		Name = "ServerValue",
		Size = UDim2.new(1, 0, 0, 13),
		Text = Settings.serverUrl(state),
		TextSize = Components.TYPE.caption,
		TextTruncate = Enum.TextTruncate.AtEnd,
		token = "SubText",
	})

	Components.label({
		parent = serverContent,
		Name = "HostLabel",
		Size = UDim2.new(1, 0, 0, 13),
		Text = "Server address (host, host:port or ws://host:port)",
		TextSize = Components.TYPE.caption,
		TextTruncate = Enum.TextTruncate.AtEnd,
		token = "SubText",
	})

	local hostInput = Components.input({
		parent = serverContent,
		Name = "HostInput",
		Size = UDim2.new(1, 0, 0, Components.ROW_HEIGHT),
		Text = state.host,
		PlaceholderText = "127.0.0.1",
	})

	local portRow = Components.frame({
		parent = serverContent,
		Name = "PortRow",
		Size = UDim2.new(1, 0, 0, Components.ROW_HEIGHT),
	})

	local portLabelWidth = INSET * 6
	Components.label({
		parent = portRow,
		Name = "PortLabel",
		Size = UDim2.new(0, portLabelWidth, 1, 0),
		Text = "Port",
		TextSize = Components.TYPE.caption,
		TextYAlignment = Enum.TextYAlignment.Center,
		token = "SubText",
	})

	local portInput = Components.input({
		parent = portRow,
		Name = "PortInput",
		Position = UDim2.fromOffset(portLabelWidth + 4, 0),
		Size = UDim2.new(1, -(portLabelWidth + 4), 1, 0),
		Text = tostring(state.port),
		PlaceholderText = tostring(Settings.DEFAULTS.port),
	})

	-- Height 0 while there is nothing to report: an invisible error must not
	-- reserve a line inside the card.
	local errorLabel = Components.label({
		parent = serverContent,
		Name = "SettingsError",
		Size = UDim2.new(1, 0, 0, 13),
		Text = "",
		TextSize = Components.TYPE.caption,
		TextTruncate = Enum.TextTruncate.AtEnd,
		token = "Danger",
	})
	errorLabel.Visible = false

	local function showError(message: string)
		if message == "" then
			errorLabel.Text = ""
			errorLabel.Visible = false
			return
		end
		errorLabel.Text = message
		errorLabel.Visible = true
	end

	local applyButton = Components.button({
		parent = serverContent,
		Name = "ApplyButton",
		Size = UDim2.new(1, 0, 0, Components.CONTROL_HEIGHT),
		Text = "Save & reconnect",
		variant = "dialog",
	})

	Components.sectionHeader({ parent = settings.scroll, Text = "Behaviour", LayoutOrder = settings.nextOrder() })

	local behaviourGroup = Components.frame({
		parent = settings.scroll,
		Name = "Behaviour",
		Size = UDim2.new(1, 0, 0, 0),
		AutomaticSize = Enum.AutomaticSize.Y,
		LayoutOrder = settings.nextOrder(),
	})
	local behaviourLayout = Instance.new("UIListLayout")
	behaviourLayout.FillDirection = Enum.FillDirection.Vertical
	behaviourLayout.SortOrder = Enum.SortOrder.LayoutOrder
	behaviourLayout.Padding = UDim.new(0, Components.SPACING)
	behaviourLayout.Parent = behaviourGroup

	local autoConnectToggle = Components.toggle({
		parent = behaviourGroup,
		Name = "AutoConnect",
		LayoutOrder = 1,
		label = "Connect automatically when Studio opens this place",
		checked = state.autoConnect,
	})

	local verboseToggle = Components.toggle({
		parent = behaviourGroup,
		Name = "Verbose",
		LayoutOrder = 2,
		label = "Verbose plugin logs",
		checked = state.verbose,
	})

	--[[
		Read-only facts about the running session. They matter once something looks
		wrong, which is what the settings view is for; the main view keeps only
		what is true at a glance.
	--]]
	Components.sectionHeader({
		parent = settings.scroll,
		Text = "Session details",
		LayoutOrder = settings.nextOrder(),
	})

	local detailsGroup = Components.frame({
		parent = settings.scroll,
		Name = "SessionDetails",
		Size = UDim2.new(1, 0, 0, 0),
		AutomaticSize = Enum.AutomaticSize.Y,
		LayoutOrder = settings.nextOrder(),
	})
	local detailsLayout = Instance.new("UIListLayout")
	detailsLayout.FillDirection = Enum.FillDirection.Vertical
	detailsLayout.SortOrder = Enum.SortOrder.LayoutOrder
	detailsLayout.Padding = UDim.new(0, Components.GAP_TIGHT)
	detailsLayout.Parent = detailsGroup

	local function addDetailField(label: string, order: number)
		local row, valueLabel = Components.field({
			parent = detailsGroup,
			Name = label,
			LayoutOrder = order,
			label = label,
			value = "—",
			stacked = true,
		})
		-- The whole block is secondary information: smaller and dimmer than the
		-- three fields the main view shows. Single line, truncated like the rest
		-- of the panel so long values never wrap and break the layout.
		valueLabel.TextSize = Components.TYPE.caption
		valueLabel.LineHeight = 14
		valueLabel.TextTruncate = Enum.TextTruncate.AtEnd
		valueLabel.AutomaticSize = Enum.AutomaticSize.None
		Theme.bind(valueLabel, "TextColor3", "SubText")
		local labelLabel = row:FindFirstChild("Label")
		if labelLabel and labelLabel:IsA("TextLabel") then
			Theme.bind(labelLabel, "TextColor3", "DimmedText")
		end
		return valueLabel
	end

	local placeValue = addDetailField("Place ID", 1)
	local scopeValue = addDetailField("Sync roots", 2)
	local protocolValue = addDetailField("Protocol", 3)

	-- Behaviour --------------------------------------------------------------

	--[[
		Progress and error reports go to Studio's Output window. They used to fill
		an activity list inside the panel, but that list occupied the bottom third of
		the window, so the same strings are printed instead.

		Only warnings and errors are printed by default — a normal session stays
		silent — and the "Verbose plugin logs" setting (or a server started with
		`--verbose`) brings the progress lines back.
	]]
	local function verboseEnabled(): boolean
		if panel.state and panel.state.verbose then
			return true
		end
		local ok, granted = pcall(function()
			return networkClient:IsVerbose()
		end)
		return ok and granted == true
	end

	local function log(level: string, message: string)
		if level ~= "warning" and level ~= "error" and not verboseEnabled() then
			return
		end
		print(string.format("[Rovue] %s: %s", level, message))
	end

	local destroyed = false
	local switching = false
	-- Filled in by `setProject`; the status line reads it so "Connected to …"
	-- names the project instead of only saying "connected".
	local projectSummary = ""

	local function setView(target: any): boolean
		local from = if main.frame.Visible then main else settings
		if from == target or switching or destroyed then
			return false
		end
		switching = true
		from.frame.Visible = false
		target.frame.Visible = true
		switching = false
		return true
	end

	local function showSettings()
		if not setView(settings) then
			return
		end
		settingsButton:setVisible(false)
		backButton:setVisible(true)
		titleLabel.Visible = false
		settingsLabel.Visible = true
		titleRow.Position = UDim2.new(0, TITLE_LEFT + TITLE_GUTTER, 0.5, 0)
	end

	local function showMain()
		if not setView(main) then
			return
		end
		settingsButton:setVisible(true)
		backButton:setVisible(false)
		titleLabel.Visible = true
		settingsLabel.Visible = false
		titleRow.Position = UDim2.new(0, TITLE_LEFT, 0.5, 0)
	end

	settingsButton.button.MouseButton1Click:Connect(showSettings)
	backButton.button.MouseButton1Click:Connect(showMain)

	local function applyStatus(connectionState: string)
		-- `disconnected` is never shown: it is the retry loop's in-between tick
		-- (the socket dropped, or the server is not up yet), not a mode. The dock
		-- stays on "Connecting…" for as long as the client keeps trying, and only
		-- `idle` — an explicit stop — says "Disconnected" again.
		local shown = if connectionState == "disconnected" then "connecting" else connectionState
		local meta = STATE_META[shown] or STATE_META.idle

		stateLabel.Text = meta.label
		stateLabelBinding:setToken(meta.token)
		stateMark:setState(shown)
		stateRuleBinding:setToken(
			if shown == "connecting" then "Warning"
			elseif shown == "connected" then "Success"
			else "DimmedText"
		)

		local online = shown == "connected"
		local line = meta.line
		local lineToken = "SubText"
		if shown == "connecting" then
			line = string.format("Connecting to %s…", Settings.serverUrl(panel.state))
			lineToken = "Warning"
		elseif online and projectSummary ~= "" then
			line = string.format("Connected to %s", projectSummary)
		end
		statusLine:set(line, lineToken)

		-- Push and Pull are never gated on the connection: off session their
		-- click is the one-shot transfer, so the only reason to touch them here
		-- is the Connect label swap below.
		-- Once a session is being opened the button is the way out of it: it says
		-- "Disconnect" from the first retry tick, not only once the socket is up.
		Components.setButtonLabel(connectButton, if shown == "idle" then "Connect" else "Disconnect")
	end

	--== One-shot action presentation ==========================================

	--[[
		Busy phase of each action, driven from Main through `panel.setActionState`.
		`nil` is the resting state; a string is one of the busy phases. The panel
		is the presentation layer: it never connects, sends or times out, it shows
		the phase Main reports while the one-shot flow runs underneath.
	--]]
	local actionPhase: { [string]: string? } = { push = nil, pull = nil }
	local actionButton: { [string]: TextButton } = { push = pushButton, pull = pullButton }

	local function actionsBusy(): boolean
		return actionPhase.push ~= nil or actionPhase.pull ~= nil
	end

	local function applyActionPresentation()
		for _, action in { "push", "pull" } do
			local button = actionButton[action]
			local phase = actionPhase[action]
			local busyLabel = if phase ~= nil then ACTION_BUSY_LABEL[action][phase] else nil
			Components.setButtonLabel(button, if busyLabel ~= nil then busyLabel else ACTION_LABEL[action])
			-- One transfer at a time: the neighbour stays visibly enabled but
			-- stops taking clicks while a transfer runs, so two queued transfers
			-- can never pile up behind labels nobody can tell apart.
			Components.setMuted(button, actionsBusy())
		end
	end

	local function saveSettings()
		local host, hintedPort = Settings.parseAddress(hostInput.Text)
		local port = hintedPort or tonumber(portInput.Text)

		if not Settings.isValidHost(host) then
			showError("Invalid host. Use a hostname, IP, host:port or ws:// URL.")
			return
		end
		if not Settings.isValidPort(port) then
			showError(string.format(
				"Invalid port. Expected a number between %d and %d.",
				Settings.PORT_RANGE.min,
				Settings.PORT_RANGE.max
			))
			return
		end

		showError("")
		local saved = Settings.save(plugin, {
			host = host,
			port = port,
			autoConnect = autoConnectToggle.checked,
			verbose = verboseToggle.checked,
		})
		panel.state = saved
		hostInput.Text = saved.host
		portInput.Text = tostring(saved.port)
		serverValue.Text = Settings.serverUrl(saved)
		networkClient:SetVerbose(saved.verbose)

		log("info", string.format("Server set to %s", Settings.serverUrl(saved)))
		if handlers and handlers.settingsChanged then
			handlers.settingsChanged(saved)
		end
	end

	applyButton.MouseButton1Click:Connect(saveSettings)
	portInput.FocusLost:Connect(function(enterPressed)
		if enterPressed then
			saveSettings()
		end
	end)
	hostInput.FocusLost:Connect(function(enterPressed)
		if enterPressed then
			saveSettings()
		end
	end)

	restoreDefaults = function()
		local defaults = Settings.reset(plugin)
		panel.state = defaults
		hostInput.Text = defaults.host
		portInput.Text = tostring(defaults.port)
		autoConnectToggle:setChecked(defaults.autoConnect)
		verboseToggle:setChecked(defaults.verbose)
		showError("")
		serverValue.Text = Settings.serverUrl(defaults)
		log("info", "Settings restored to defaults")
		if handlers and handlers.settingsChanged then
			handlers.settingsChanged(defaults)
		end
	end

	autoConnectToggle.onChange = function(checked)
		panel.state = Settings.save(plugin, {
			host = panel.state.host,
			port = panel.state.port,
			autoConnect = checked,
			verbose = verboseToggle.checked,
		})
	end
	verboseToggle.onChange = function(checked)
		-- The network client is the live source of truth for verbosity (the
		-- server can grant it too), and `panel.state` is refreshed so the log
		-- gate above sees the new value immediately.
		networkClient:SetVerbose(checked)
		panel.state = Settings.save(plugin, {
			host = panel.state.host,
			port = panel.state.port,
			autoConnect = autoConnectToggle.checked,
			verbose = checked,
		})
	end

	connectButton.MouseButton1Click:Connect(function()
		if not handlers then
			return
		end
		-- Same rule as the label: the button drops the session (or the connection
		-- attempt) whenever there is one, and only opens one from `idle`.
		if (networkClient.state or "idle") == "idle" then
			if handlers.connect then
				handlers.connect()
			end
		elseif handlers.disconnect then
			handlers.disconnect()
		end
	end)

	--[[
		Off session this click is the one-shot promise: Main connects, transfers,
		then disconnects (leaving a live autoConnect session alone), which is why
		the button never disables. While a transfer runs the buttons are muted and
		the guard is belt-and-braces: `Active = false` blocks the hit on some
		Studio builds but not all, so the busy check here is what actually
		refuses the second click.

		One queued transfer is the cap. When Main starts a phase it reports both
		side back through `setActionState`, so during a run the neighbour shows its
		resting label, dimmed — the click the user already made stays the story.
	--]]
	pushButton.MouseButton1Click:Connect(function()
		if actionsBusy() then
			return
		end
		if handlers and handlers.pushToDisk then
			-- Presentation only: Main owns connecting, the send and the phases.
			handlers.pushToDisk()
		end
	end)

	pullButton.MouseButton1Click:Connect(function()
		if actionsBusy() then
			return
		end
		if handlers and handlers.pullToStudio then
			handlers.pullToStudio()
		end
	end)

	widget:GetPropertyChangedSignal("Enabled"):Connect(function()
		if handlers and handlers.visibilityChanged then
			handlers.visibilityChanged(widget.Enabled)
		end
	end)

	networkClient.OnStateChanged:Connect(function(connectionState: string)
		applyStatus(connectionState)
		local messages = {
			connecting = "Connecting to the Rovue server…",
			connected = "Connected to the Rovue server",
			idle = "Connect to start syncing",
		}
		local levels = {
			connecting = "info",
			connected = "success",
			idle = "info",
		}
		local message = messages[connectionState]
		if message then
			log(levels[connectionState] or "info", message)
		end
	end)

	Theme.watch()
	applyStatus(networkClient.state)

	--[[
		Applies the project information advertised by the server handshake.
	]]
	function panel.setProject(data: any)
		if type(data) ~= "table" then
			return
		end
		projectValue.Text = string.format("%s %s", tostring(data.name or "Rovue"), tostring(data.version or ""))
		if data.placeId and tonumber(data.placeId) ~= 0 then
			placeValue.Text = tostring(data.placeId)
		else
			placeValue.Text = "any"
		end
		modeValue.Text = tostring(data.syncMode or "—")
		conflictsValue.Text = tostring(data.priority or "—")
		local roots = if data.syncRoots == false then "children only" else "services + children"
		local rules = if type(data.sync) == "table" then #data.sync else 0
		scopeValue.Text = string.format("%s, %d rule(s)", roots, rules)
		protocolValue.Text = string.format(
			"server %s / plugin %s",
			tostring(data.protocolVersion or "?"),
			tostring(networkClient.PROTOCOL_VERSION or "?")
		)

		-- Name the project in the status line now that the handshake landed.
		local parts = {}
		for _, part in { tostring(data.name or "Rovue"), tostring(data.version or "") } do
			if part ~= "" then
				table.insert(parts, part)
			end
		end
		if data.syncMode then
			table.insert(parts, string.format("%s mode", tostring(data.syncMode)))
		end
		projectSummary = table.concat(parts, " ")
		applyStatus(networkClient.state)
	end

	function panel.log(level: string, message: string)
		log(level, message)
	end

	--[[
		Reports where a one-shot transfer stands. `action` is "push" or "pull";
		`phase` is one of:

			"idle"     resting — clickable, resting label
			"waiting"  the click landed while the server was down; Main is
			           holding it until the server answers
			"acting"   the transfer was sent; waiting for the server's ack
		(and Main returns to "idle" when the ack lands, the transfer fails or the
		user disconnects first — the panel never ends a phase on its own).

		Presentation only: labels swap to "Waiting…" / "Pushing…" / "Pulling…"
		while busy, and both buttons mute so a second transfer cannot queue.
		Unknown actions or phases warn and leave the buttons exactly as they were,
		so a Main-side typo cannot strand a half-rendered state.
	--]]
	function panel.setActionState(action: string, phase: string)
		if actionButton[action] == nil then
			log("warning", string.format("Unknown one-shot action '%s'", tostring(action)))
			return
		end
		if not ACTION_PHASES[phase] then
			log("warning", string.format("Unknown one-shot phase '%s' (%s)", tostring(phase), action))
			return
		end
		actionPhase[action] = if phase == "idle" then nil else phase
		applyActionPresentation()
	end

	--[[
		Coarse variant of `setActionState` for callers that only know "a transfer
		is running": true puts both buttons under the acting wording, false
		returns both to idle. Phase-detail callers should use setActionState.
	--]]
	function panel.setActionsBusy(busy: boolean)
		if busy then
			panel.setActionState("push", "acting")
			panel.setActionState("pull", "acting")
		else
			panel.setActionState("push", "idle")
			panel.setActionState("pull", "idle")
		end
	end

	-- Current phase of an action: "idle", "waiting" or "acting". Lets Main ask
	-- before it launches another one-shot run.
	function panel.getActionState(action: string): string
		return actionPhase[action] or "idle"
	end

	function panel.setVisible(visible: boolean)
		widget.Enabled = visible
	end

	function panel.isVisible(): boolean
		return widget.Enabled
	end

	function panel.destroy()
		destroyed = true
		widget:Destroy()
	end

	log("info", "Rovue ready on " .. Settings.serverUrl(state))

	return panel
end

return Panel
