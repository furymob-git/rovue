--!strict
--[[
	Panel
	The main Rovue window: connection state, one-click sync actions, server
	settings and a live activity log. It docks like any other Studio window and
	is painted from Theme tokens, so it matches whichever Studio theme is active.

	The activity log is virtualized: only the rows inside the visible window
	exist as instances, so a long session never degrades.
--]]

local Theme = require(script.Parent.Theme)
local Components = require(script.Parent.Components)
local Settings = require(script.Parent.Parent.Settings)

local Panel = {}

local WIDGET_ID = "RovuePanel"
local HEADER_HEIGHT = 56
local LOG_HEIGHT = 190
local LOG_ROW_HEIGHT = 22
local MAX_LOG_ENTRIES = 1000

local LEVEL_TOKENS: { [string]: { text: string, background: string } } = {
	info = { text = "SubText", background = "Surface" },
	success = { text = "Success", background = "SuccessBackground" },
	warning = { text = "Warning", background = "WarningBackground" },
	error = { text = "Danger", background = "DangerBackground" },
}

local STATE_LABELS: { [string]: { text: string, token: string } } = {
	idle = { text = "Disconnected", token = "SubText" },
	connecting = { text = "Connecting…", token = "Warning" },
	connected = { text = "Connected", token = "Success" },
	disconnected = { text = "Offline", token = "Danger" },
}

local function statusPill(parent: Instance)
	local pill = Components.label({
		parent = parent,
		Name = "StatusPill",
		Size = UDim2.new(0, 108, 0, 22),
		Position = UDim2.new(1, -120, 0, 17),
		Text = "Disconnected",
		TextSize = 12,
		TextXAlignment = Enum.TextXAlignment.Center,
		TextYAlignment = Enum.TextYAlignment.Center,
		bold = true,
		ClipsDescendants = true,
	})
	pill.BackgroundTransparency = 0
	Theme.bind(pill, "BackgroundColor3", "Surface")
	Components.corner(pill, 11)
	Components.stroke(pill, "Border")

	local binding = Theme.bind(pill, "TextColor3", "SubText")
	return { frame = pill, binding = binding }
end

--[[
	Creates (or returns) the Rovue dock window and its contents.
	`handlers` may provide: connect, disconnect, pushToStudio, pullToDisk,
	settingsChanged, visibilityChanged.
]]
function Panel.new(plugin: Plugin, networkClient: any, handlers: any)
	local state = Settings.load(plugin)
	local logEntries: { any } = {}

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

	Components.label({
		parent = header,
		Name = "Title",
		Position = UDim2.new(0, 12, 0, 10),
		Size = UDim2.new(1, -140, 0, 18),
		Text = "Rovue",
		TextSize = 14,
		bold = true,
		token = "HeaderText",
	})

	local subtitle = Components.label({
		parent = header,
		Name = "Subtitle",
		Position = UDim2.new(0, 12, 0, 30),
		Size = UDim2.new(1, -140, 0, 14),
		Text = Settings.serverUrl(state),
		TextSize = 11,
		token = "SubText",
		TextTruncate = Enum.TextTruncate.AtEnd,
	})

	local pill = statusPill(header)

	Components.divider({ parent = header, Position = UDim2.new(0, 0, 1, -1), Size = UDim2.new(1, 0, 0, 1) })

	-- Body -------------------------------------------------------------------
	local body = Components.frame({
		parent = root,
		Name = "Body",
		Position = UDim2.new(0, 0, 0, HEADER_HEIGHT),
		Size = UDim2.new(1, 0, 1, -HEADER_HEIGHT),
	})
	body.BackgroundTransparency = 1

	local scroll = Instance.new("ScrollingFrame")
	scroll.Name = "Sections"
	scroll.Size = UDim2.new(1, 0, 1, 0)
	scroll.BackgroundTransparency = 1
	scroll.BorderSizePixel = 0
	scroll.ScrollBarThickness = 6
	scroll.AutomaticCanvasSize = Enum.AutomaticSize.Y
	scroll.CanvasSize = UDim2.new(0, 0, 0, 0)
	scroll.ElasticBehavior = Enum.ElasticBehavior.Never
	scroll.Parent = body
	Theme.bind(scroll, "ScrollBarImageColor3", "ScrollBar")

	local layout = Instance.new("UIListLayout")
	layout.FillDirection = Enum.FillDirection.Vertical
	layout.SortOrder = Enum.SortOrder.LayoutOrder
	layout.Padding = UDim.new(0, Components.SPACING)
	layout.Parent = scroll
	Components.padding(
		scroll,
		Components.WINDOW_PADDING,
		Components.WINDOW_PADDING,
		Components.WINDOW_PADDING,
		Components.WINDOW_PADDING
	)

	local order = 0
	local function nextOrder(): number
		order += 1
		return order
	end

	-- Actions ----------------------------------------------------------------
	Components.sectionHeader({ parent = scroll, Text = "Actions", LayoutOrder = nextOrder() })

	local actions = Components.frame({
		parent = scroll,
		Name = "Actions",
		Size = UDim2.new(1, 0, 0, Components.CONTROL_HEIGHT),
		LayoutOrder = nextOrder(),
	})
	local actionLayout = Instance.new("UIListLayout")
	actionLayout.FillDirection = Enum.FillDirection.Horizontal
	actionLayout.SortOrder = Enum.SortOrder.LayoutOrder
	actionLayout.Padding = UDim.new(0, 6)
	actionLayout.Parent = actions

	local connectButton = Components.button({
		parent = actions,
		Name = "ConnectButton",
		Size = UDim2.new(0, 100, 1, 0),
		Text = "Connect",
		variant = "primary",
		LayoutOrder = 1,
	})

	local pushButton = Components.button({
		parent = actions,
		Name = "PushButton",
		Size = UDim2.new(0, 76, 1, 0),
		Text = "Push",
		LayoutOrder = 2,
		disabled = true,
	})

	local pullButton = Components.button({
		parent = actions,
		Name = "PullButton",
		Size = UDim2.new(0, 76, 1, 0),
		Text = "Pull",
		LayoutOrder = 3,
		disabled = true,
	})

	Components.label({
		parent = scroll,
		Name = "ActionsHint",
		Size = UDim2.new(1, 0, 0, 14),
		Text = "Push = disk → Studio · Pull = Studio → disk",
		TextSize = 11,
		LayoutOrder = nextOrder(),
		token = "DimmedText",
	})

	-- Status -----------------------------------------------------------------
	Components.sectionHeader({ parent = scroll, Text = "Status", LayoutOrder = nextOrder() })

	local statusBox = Components.panel({
		parent = scroll,
		Name = "Status",
		Size = UDim2.new(1, 0, 0, 0),
		AutomaticSize = Enum.AutomaticSize.Y,
		LayoutOrder = nextOrder(),
	})
	Components.padding(statusBox, 6, 12, 6, 12)

	local statusLayout = Instance.new("UIListLayout")
	statusLayout.FillDirection = Enum.FillDirection.Vertical
	statusLayout.SortOrder = Enum.SortOrder.LayoutOrder
	statusLayout.Padding = UDim.new(0, 2)
	statusLayout.Parent = statusBox

	local statusFieldOrder = 0
	local function addField(label: string, value: string, token: string?)
		statusFieldOrder += 1
		local _, valueLabel = Components.field({
			parent = statusBox,
			LayoutOrder = statusFieldOrder,
			label = label,
			value = value,
			token = token,
		})
		return valueLabel
	end

	local projectValue = addField("Project", "—")
	local serverValue = addField("Server", Settings.serverUrl(state), "Link")
	local modeValue = addField("Mode", "—")
	local priorityValue = addField("Conflicts", "—")
	local placeValue = addField("Place ID", "—")
	local scopeValue = addField("Sync roots", "—")
	local protocolValue = addField("Protocol", "—")

	-- Settings ---------------------------------------------------------------
	local settingsBox
	local _, settingsTitle = Components.sectionHeader({
		parent = scroll,
		Name = "SettingsHeader",
		Text = "Settings ▾",
		LayoutOrder = nextOrder(),
		onClick = function()
			settingsBox.Visible = not settingsBox.Visible
			settingsTitle.Text = if settingsBox.Visible then "SETTINGS ▾" else "SETTINGS ▸"
		end,
	})

	settingsBox = Components.panel({
		parent = scroll,
		Name = "Settings",
		Size = UDim2.new(1, 0, 0, 0),
		AutomaticSize = Enum.AutomaticSize.Y,
		LayoutOrder = nextOrder(),
	})
	Components.padding(settingsBox, 10, 12, 10, 12)

	local settingsLayout = Instance.new("UIListLayout")
	settingsLayout.FillDirection = Enum.FillDirection.Vertical
	settingsLayout.SortOrder = Enum.SortOrder.LayoutOrder
	settingsLayout.Padding = UDim.new(0, 8)
	settingsLayout.Parent = settingsBox

	Components.label({
		parent = settingsBox,
		Name = "HostLabel",
		Size = UDim2.new(1, 0, 0, 16),
		Text = "Server address (host, host:port or ws://host:port)",
		TextSize = 11,
		LayoutOrder = 1,
		token = "SubText",
	})

	local hostInput = Components.input({
		parent = settingsBox,
		Name = "HostInput",
		Size = UDim2.new(1, 0, 0, Components.ROW_HEIGHT),
		Text = state.host,
		PlaceholderText = "127.0.0.1",
		LayoutOrder = 2,
	})

	local portRow = Components.frame({
		parent = settingsBox,
		Name = "PortRow",
		Size = UDim2.new(1, 0, 0, Components.ROW_HEIGHT),
		LayoutOrder = 3,
	})

	Components.label({
		parent = portRow,
		Name = "PortLabel",
		Size = UDim2.new(0, 120, 1, 0),
		Text = "Port",
		TextYAlignment = Enum.TextYAlignment.Center,
		token = "SubText",
	})

	local portInput = Components.input({
		parent = portRow,
		Name = "PortInput",
		Position = UDim2.new(0, 120, 0, 0),
		Size = UDim2.new(1, -120, 1, 0),
		Text = tostring(state.port),
		PlaceholderText = tostring(Settings.DEFAULTS.port),
	})

	local errorLabel = Components.label({
		parent = settingsBox,
		Name = "SettingsError",
		Size = UDim2.new(1, 0, 0, 16),
		Text = "",
		TextSize = 11,
		LayoutOrder = 4,
		token = "Danger",
	})
	errorLabel.Visible = false

	local actionsRow = Components.frame({
		parent = settingsBox,
		Name = "SettingsActions",
		Size = UDim2.new(1, 0, 0, Components.CONTROL_HEIGHT),
		LayoutOrder = 5,
	})
	local actionsRowLayout = Instance.new("UIListLayout")
	actionsRowLayout.FillDirection = Enum.FillDirection.Horizontal
	actionsRowLayout.SortOrder = Enum.SortOrder.LayoutOrder
	actionsRowLayout.Padding = UDim.new(0, 6)
	actionsRowLayout.Parent = actionsRow

	local applyButton = Components.button({
		parent = actionsRow,
		Name = "ApplyButton",
		Size = UDim2.new(0.5, -3, 1, 0),
		Text = "Save & reconnect",
		variant = "dialog",
		LayoutOrder = 1,
	})
	local resetButton = Components.button({
		parent = actionsRow,
		Name = "ResetButton",
		Size = UDim2.new(0.5, -3, 1, 0),
		Text = "Restore defaults",
		LayoutOrder = 2,
	})

	local autoConnectToggle = Components.toggle({
		parent = settingsBox,
		Name = "AutoConnect",
		Size = UDim2.new(1, 0, 0, Components.ROW_HEIGHT),
		LayoutOrder = 6,
		label = "Connect automatically when Studio opens this place",
		checked = state.autoConnect,
	})

	local verboseToggle = Components.toggle({
		parent = settingsBox,
		Name = "Verbose",
		Size = UDim2.new(1, 0, 0, Components.ROW_HEIGHT),
		LayoutOrder = 7,
		label = "Verbose plugin logs",
		checked = state.verbose,
	})

	-- Activity ---------------------------------------------------------------
	local logList
	Components.sectionHeader({
		parent = scroll,
		Name = "ActivityHeader",
		Text = "Activity",
		LayoutOrder = nextOrder(),
		actionText = "Clear",
		onAction = function()
			table.clear(logEntries)
			logList:setCount(0)
		end,
	})

	logList = Components.virtualList({
		parent = scroll,
		Name = "Activity",
		Size = UDim2.new(1, 0, 0, LOG_HEIGHT),
		LayoutOrder = nextOrder(),
		rowHeight = LOG_ROW_HEIGHT,
		spacing = 1,
		emptyText = "No activity yet. Press Connect to start syncing.",
		render = function(row: Frame, index: number)
			local entry = logEntries[index]
			if not entry then
				return
			end
			local level = LEVEL_TOKENS[entry.level] or LEVEL_TOKENS.info

			local time = Components.label({
				parent = row,
				Name = "Time",
				Size = UDim2.new(0, 56, 1, 0),
				Text = entry.time,
				TextSize = 11,
				token = "DiffLineNumber",
			})
			time.TextYAlignment = Enum.TextYAlignment.Center

			Components.badge({
				parent = row,
				Name = "Level",
				Position = UDim2.new(0, 58, 0, 2),
				Size = UDim2.new(0, 66, 0, LOG_ROW_HEIGHT - 4),
				Text = string.upper(entry.level),
				token = level.text,
				backgroundToken = level.background,
			})

			local message = Components.label({
				parent = row,
				Name = "Message",
				Position = UDim2.new(0, 130, 0, 0),
				Size = UDim2.new(1, -130, 1, 0),
				Text = entry.message,
				TextSize = 11,
				TextTruncate = Enum.TextTruncate.AtEnd,
				token = "Text",
			})
			message.TextYAlignment = Enum.TextYAlignment.Center
		end,
	})

	-- Behaviour --------------------------------------------------------------

	local function pushLog(level: string, message: string)
		table.insert(logEntries, 1, {
			level = level,
			message = message,
			time = os.date("%H:%M:%S"),
		})
		while #logEntries > MAX_LOG_ENTRIES do
			table.remove(logEntries)
		end
		logList:setCount(#logEntries)
	end

	local function applyStatus(connectionState: string)
		local label = STATE_LABELS[connectionState] or STATE_LABELS.idle
		pill.frame.Text = label.text
		pill.binding:setToken(label.token)

		local online = connectionState == "connected"
		connectButton.Text = if online then "Disconnect" else "Connect"
		Components.setEnabled(pushButton, online)
		Components.setEnabled(pullButton, online)
	end

	local function saveSettings()
		local host, hintedPort = Settings.parseAddress(hostInput.Text)
		local port = hintedPort or tonumber(portInput.Text)

		if not Settings.isValidHost(host) then
			errorLabel.Text = "Invalid host. Use a hostname, IP, host:port or ws:// URL."
			errorLabel.Visible = true
			return
		end
		if not Settings.isValidPort(port) then
			errorLabel.Text = string.format(
				"Invalid port. Expected a number between %d and %d.",
				Settings.PORT_RANGE.min,
				Settings.PORT_RANGE.max
			)
			errorLabel.Visible = true
			return
		end

		errorLabel.Visible = false
		local saved = Settings.save(plugin, {
			host = host,
			port = port,
			autoConnect = autoConnectToggle.checked,
			verbose = verboseToggle.checked,
		})
		panel.state = saved
		hostInput.Text = saved.host
		portInput.Text = tostring(saved.port)
		subtitle.Text = Settings.serverUrl(saved)
		serverValue.Text = Settings.serverUrl(saved)
		networkClient:SetVerbose(saved.verbose)

		pushLog("info", string.format("Server set to %s", Settings.serverUrl(saved)))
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

	resetButton.MouseButton1Click:Connect(function()
		local defaults = Settings.reset(plugin)
		panel.state = defaults
		hostInput.Text = defaults.host
		portInput.Text = tostring(defaults.port)
		autoConnectToggle:setChecked(defaults.autoConnect)
		verboseToggle:setChecked(defaults.verbose)
		errorLabel.Visible = false
		subtitle.Text = Settings.serverUrl(defaults)
		serverValue.Text = Settings.serverUrl(defaults)
		pushLog("info", "Settings restored to defaults")
		if handlers and handlers.settingsChanged then
			handlers.settingsChanged(defaults)
		end
	end)

	autoConnectToggle.onChange = function(checked)
		Settings.save(plugin, {
			host = panel.state.host,
			port = panel.state.port,
			autoConnect = checked,
			verbose = verboseToggle.checked,
		})
	end
	verboseToggle.onChange = function(checked)
		Settings.save(plugin, {
			host = panel.state.host,
			port = panel.state.port,
			autoConnect = autoConnectToggle.checked,
			verbose = checked,
		})
		networkClient:SetVerbose(checked)
	end

	connectButton.MouseButton1Click:Connect(function()
		if handlers and (handlers.connect or handlers.disconnect) then
			if networkClient:IsConnected() then
				handlers.disconnect()
			else
				handlers.connect()
			end
		end
	end)

	pushButton.MouseButton1Click:Connect(function()
		if handlers and handlers.pushToStudio then
			handlers.pushToStudio()
		end
	end)

	pullButton.MouseButton1Click:Connect(function()
		if handlers and handlers.pullToDisk then
			handlers.pullToDisk()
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
			disconnected = "Server unreachable, retrying…",
			idle = "Sync stopped",
		}
		local levels = {
			connecting = "info",
			connected = "success",
			disconnected = "warning",
			idle = "info",
		}
		local message = messages[connectionState]
		if message then
			pushLog(levels[connectionState] or "info", message)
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
		priorityValue.Text = tostring(data.priority or "—")
		local roots = if data.syncRoots == false then "children only" else "services + children"
		local rules = if type(data.sync) == "table" then #data.sync else 0
		scopeValue.Text = string.format("%s, %d rule(s)", roots, rules)
		protocolValue.Text = string.format(
			"server %s / plugin %s",
			tostring(data.protocolVersion or "?"),
			tostring(networkClient.PROTOCOL_VERSION or "?")
		)
	end

	function panel.log(level: string, message: string)
		pushLog(level, message)
	end

	function panel.setVisible(visible: boolean)
		widget.Enabled = visible
	end

	function panel.isVisible(): boolean
		return widget.Enabled
	end

	function panel.destroy()
		widget:Destroy()
	end

	pushLog("info", "Rovue ready on " .. Settings.serverUrl(state))

	return panel
end

return Panel
