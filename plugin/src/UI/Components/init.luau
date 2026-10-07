--!strict
--[[
	Components
	Small factory functions that build Studio-looking widgets out of the Theme
	tokens, so every panel in the plugin shares the same metrics, fonts and
	colors as Studio itself.

	Everything returns plain Instances (except `virtualList` and `chipGroup`,
	which return small objects with methods) so layouts stay readable.
--]]

local Theme = require(script.Parent.Theme)

local Components = {}

-- Studio lays its own plugin panels out on a 4px grid; staying on it is what
-- makes hand-built UI read as native instead of hand-tuned.
Components.SPACING = 8
Components.ROW_HEIGHT = 22
Components.CONTROL_HEIGHT = 26
Components.WINDOW_PADDING = 12

local STUDIO_FONT = Enum.Font.SourceSans
local STUDIO_FONT_BOLD = Enum.Font.SourceSansBold
local DEFAULT_RADIUS = 4

local BASE_PROPS = {
	"Name",
	"Size",
	"Position",
	"AnchorPoint",
	"LayoutOrder",
	"ZIndex",
	"Visible",
	"ClipsDescendants",
	"BackgroundTransparency",
	"BorderSizePixel",
	"AutomaticSize",
}

local TEXT_PROPS = {
	"Text",
	"Font",
	"TextSize",
	"TextXAlignment",
	"TextYAlignment",
	"TextWrapped",
	"TextTruncate",
	"RichText",
	"TextScaled",
	"TextTransparency",
	"LineHeight",
}

local INPUT_PROPS = {
	"PlaceholderText",
	"ClearTextOnFocus",
	"TextEditable",
	"MultiLine",
	"Text",
}

local function applyProps(target: Instance, props: any, keys: { string })
	if props == nil then
		return target
	end
	for _, key in ipairs(keys) do
		local value = props[key]
		if value ~= nil then
			local ok = pcall(function()
				(target :: any)[key] = value
			end)
			if not ok then
				warn(string.format("[Rovue UI] Could not set %s on %s", key, target.ClassName))
			end
		end
	end
	return target
end

local function new(className: string, parent: Instance?): any
	local instance = Instance.new(className)
	instance.Parent = parent
	return instance
end

--[[
	Destroys every child of an object. Used before a recycled list row is
	repainted, so no stale element survives the rebind.
]]
function Components.clear(target: Instance)
	for _, child in ipairs(target:GetChildren()) do
		child:Destroy()
	end
end

function Components.corner(target: Instance, radius: number?): UICorner
	local corner = new("UICorner", target) :: UICorner
	corner.CornerRadius = UDim.new(0, radius or DEFAULT_RADIUS)
	return corner
end

--[[
	Adds a 1px themed outline. Studio separates surfaces with the `Border`
	style guide color instead of a shadow, so panels get the same treatment.
]]
function Components.stroke(target: Instance, token: string?, thickness: number?): UIStroke
	local stroke = new("UIStroke", target) :: UIStroke
	stroke.Thickness = thickness or 1
	stroke.ApplyStrokeMode = Enum.ApplyStrokeMode.Border
	Theme.bind(stroke, "Color", token or "Border")
	return stroke
end

function Components.padding(target: Instance, top: number, right: number, bottom: number, left: number)
	local padding = new("UIPadding", target) :: UIPadding
	padding.PaddingTop = UDim.new(0, top)
	padding.PaddingRight = UDim.new(0, right)
	padding.PaddingBottom = UDim.new(0, bottom)
	padding.PaddingLeft = UDim.new(0, left)
	return padding
end

--[[
	An elevated surface: window background color, rounded corners and a themed
	outline. This is the base of every card/row in the plugin.
]]
function Components.panel(props: any): Frame
	local frame = new("Frame", props and props.parent) :: Frame
	frame.BackgroundColor3 = Theme.color("Window")
	frame.BorderSizePixel = 0
	applyProps(frame, props, BASE_PROPS)
	Theme.bind(frame, "BackgroundColor3", (props and props.token) or "Surface")
	Components.corner(frame, props and props.radius)
	Components.stroke(frame, props and props.borderToken)
	return frame
end

--[[
	A transparent layout container. Defaults to filling its parent so it can be
	used as a section root.
]]
function Components.frame(props: any): Frame
	local frame = new("Frame", props and props.parent) :: Frame
	frame.BackgroundColor3 = Theme.color("Window")
	frame.BackgroundTransparency = 1
	frame.BorderSizePixel = 0
	applyProps(frame, props, BASE_PROPS)
	if props and props.token then
		frame.BackgroundTransparency = props.transparency or 0
		Theme.bind(frame, "BackgroundColor3", props.token)
	end
	return frame
end

--[[
	A text label using Studio's default font.
]]
function Components.label(props: any): TextLabel
	local label = new("TextLabel", props and props.parent) :: TextLabel
	label.BackgroundTransparency = 1
	label.BorderSizePixel = 0
	label.Font = if props and props.bold then STUDIO_FONT_BOLD else STUDIO_FONT
	label.TextSize = if props and props.textSize then props.textSize else 13
	label.TextXAlignment = Enum.TextXAlignment.Left
	label.Text = if props and props.text then props.text else ""
	applyProps(label, props, BASE_PROPS)
	applyProps(label, props, TEXT_PROPS)
	Theme.bind(label, "TextColor3", (props and props.token) or "Text")
	return label
end

--[[
	Studio-styled button. Hover and press states come from the theme's own
	modifiers, so the button reacts exactly like a native Studio button.
	`variant` is one of "default", "primary", "dialog".
]]
--[[
	Live state of every button created here, so `Components.setEnabled` can flip
	a button between its normal and disabled Studio colors at any time.
--]]
local buttonStates: { [TextButton]: { background: any, enabled: boolean } } = {}

--[[
	Enables or disables a button built by `Components.button`. Disabled buttons
	use the theme's Disabled modifier instead of a hardcoded gray.
--]]
function Components.setEnabled(button: TextButton, enabled: boolean)
	local buttonState = buttonStates[button]
	if not buttonState then
		button.Active = enabled
		return
	end
	buttonState.enabled = enabled
	button.Active = enabled
	button.TextTransparency = if enabled then 0 else 0.5
	buttonState.background:setState(if enabled then "Default" else "Disabled")
end

function Components.button(props: any): TextButton
	local variant = (props and props.variant) or "default"
	local backgroundToken = if variant == "primary" then "Primary" else if variant == "dialog" then "DialogButton" else "Button"
	local textToken = if variant == "primary" then "PrimaryText" else if variant == "dialog" then "DialogButtonText" else "ButtonText"

	local button = new("TextButton", props and props.parent) :: TextButton
	button.AutoButtonColor = false
	button.BorderSizePixel = 0
	button.Font = STUDIO_FONT_BOLD
	button.TextSize = if props and props.textSize then props.textSize else 13
	button.Text = if props and props.text then props.text else ""
	button.BackgroundColor3 = Theme.color(backgroundToken)
	applyProps(button, props, BASE_PROPS)
	applyProps(button, props, TEXT_PROPS)

	local background = Theme.bind(button, "BackgroundColor3", backgroundToken)
	Theme.bind(button, "TextColor3", textToken)

	local buttonState = { background = background, enabled = not (props and props.disabled) }
	buttonStates[button] = buttonState
	button.Destroying:Once(function()
		buttonStates[button] = nil
	end)

	if variant == "dialog" then
		Components.stroke(button, "DialogButtonBorder")
	elseif variant ~= "primary" then
		Components.stroke(button, "ButtonBorder")
	end

	local pressed = false
	local hovering = false
	button.MouseEnter:Connect(function()
		hovering = true
		if buttonState.enabled and not pressed then
			background:setState("Hover")
		end
	end)
	button.MouseLeave:Connect(function()
		hovering = false
		pressed = false
		if buttonState.enabled then
			background:setState("Default")
		end
	end)
	button.MouseButton1Down:Connect(function()
		if buttonState.enabled then
			pressed = true
			background:setState("Pressed")
		end
	end)
	button.MouseButton1Up:Connect(function()
		pressed = false
		if buttonState.enabled then
			background:setState(if hovering then "Hover" else "Default")
		end
	end)

	Components.corner(button, props and props.radius)
	Components.setEnabled(button, buttonState.enabled)
	return button
end

--[[
	A row of Studio "filter" chips (the same widget as Studio's filter buttons),
	used for the diff filters. Returns an object with `add`, `setActive` and
	`getActive`.
]]
function Components.chipGroup(props: any)
	local group = { chips = {}, active = nil, onSelect = props and props.onSelect }

	local frame = new("Frame", props and props.parent) :: Frame
	frame.BackgroundTransparency = 1
	frame.BorderSizePixel = 0
	frame.Size = UDim2.new(1, 0, 0, 26)
	applyProps(frame, props, BASE_PROPS)

	local layout = new("UIListLayout", frame) :: UIListLayout
	layout.FillDirection = Enum.FillDirection.Horizontal
	layout.SortOrder = Enum.SortOrder.LayoutOrder
	layout.Padding = UDim.new(0, 6)
	layout.VerticalAlignment = Enum.VerticalAlignment.Center

	group.frame = frame
	group.setActive = function(self, name: string)
		self.active = name
		for chipName, chip in pairs(self.chips) do
			chip.binding:setState(if chipName == name then "Selected" else "Default")
		end
	end

	group.add = function(self, name: string, text: string, order: number?)
		local chip = new("TextButton", frame) :: TextButton
		chip.Name = "Chip_" .. name
		chip.AutoButtonColor = false
		chip.BorderSizePixel = 0
		chip.Font = STUDIO_FONT
		chip.TextSize = 12
		chip.Text = text
		chip.Size = UDim2.new(0, 0, 1, 0)
		chip.AutomaticSize = Enum.AutomaticSize.X
		chip.LayoutOrder = order or 0
		Components.padding(chip, 0, 10, 0, 10)
		Components.corner(chip, 12)

		local binding = Theme.bind(chip, "BackgroundColor3", "Chip")
		Theme.bind(chip, "TextColor3", "ChipText")
		Components.stroke(chip, "ChipBorder")

		chip.MouseEnter:Connect(function()
			if self.active ~= name then
				binding:setState("Hover")
			end
		end)
		chip.MouseLeave:Connect(function()
			binding:setState(if self.active == name then "Selected" else "Default")
		end)
		chip.MouseButton1Click:Connect(function()
			self:setActive(name)
			if self.onSelect then
				self.onSelect(name)
			end
		end)

		self.chips[name] = { button = chip, binding = binding, text = text }
		return chip
	end

	group.setLabel = function(self, name: string, text: string)
		local chip = self.chips[name]
		if chip then
			chip.text = text
			chip.button.Text = text
		end
	end

	return group
end

--[[
	A themed text field with a Studio input border.
]]
function Components.input(props: any): TextBox
	local input = new("TextBox", props and props.parent) :: TextBox
	input.BackgroundColor3 = Theme.color("Input")
	input.BorderSizePixel = 0
	input.Font = STUDIO_FONT
	input.TextSize = 13
	input.TextXAlignment = Enum.TextXAlignment.Left
	input.Text = ""
	input.ClearTextOnFocus = false
	input.ClipsDescendants = true
	applyProps(input, props, BASE_PROPS)
	applyProps(input, props, INPUT_PROPS)
	Theme.bind(input, "BackgroundColor3", "Input")
	Theme.bind(input, "TextColor3", "InputText")
	Theme.bind(input, "PlaceholderColor3", "InputPlaceholder")
	Components.padding(input, 0, 8, 0, 8)
	Components.corner(input, 3)
	Components.stroke(input, "InputBorder")
	return input
end

--[[
	A Studio-style checkbox row: `Check`, `CheckBorder` and `CheckIndicator`
	style guide colors, exactly like Studio's own checkbox.
]]
function Components.toggle(props: any)
	local state = { checked = (props and props.checked) == true, onChange = props and props.onChange }

	local row = Components.frame({
		parent = props and props.parent,
		Name = (props and props.name) or "Toggle",
		Size = (props and props.size) or UDim2.new(1, 0, 0, Components.ROW_HEIGHT),
		Position = props and props.position,
		LayoutOrder = props and props.layoutOrder,
	})

	local box = new("TextButton", row) :: TextButton
	box.Name = "Box"
	box.AutoButtonColor = false
	box.Size = UDim2.new(0, 16, 0, 16)
	box.Position = UDim2.new(0, 0, 0.5, -8)
	box.Text = ""
	box.BorderSizePixel = 0
	Theme.bind(box, "BackgroundColor3", "Check")
	Components.corner(box, 3)
	Components.stroke(box, "CheckBorder")

	local check = Components.label({
		parent = box,
		Name = "Check",
		Size = UDim2.new(1, 0, 1, 0),
		Text = "✓",
		TextSize = 13,
		TextXAlignment = Enum.TextXAlignment.Center,
		bold = true,
		token = "CheckIndicator",
	})
	check.Visible = state.checked

	-- A transparent TextButton rather than a TextLabel: `MouseButton1Click` only
	-- exists on GuiButton, so the wording has to be a real button to be clickable.
	local label = new("TextButton", row) :: TextButton
	label.Name = "Label"
	label.Position = UDim2.new(0, 24, 0, 0)
	label.Size = UDim2.new(1, -24, 1, 0)
	label.BackgroundTransparency = 1
	label.BorderSizePixel = 0
	label.AutoButtonColor = false
	label.Font = STUDIO_FONT
	label.TextSize = 13
	label.TextXAlignment = Enum.TextXAlignment.Left
	label.TextYAlignment = Enum.TextYAlignment.Center
	label.Text = (props and props.label) or ""
	Theme.bind(label, "TextColor3", "Text")

	state.setChecked = function(self, checked: boolean)
		self.checked = checked
		check.Visible = checked
	end

	local function toggle()
		state:setChecked(not state.checked)
		if state.onChange then
			state.onChange(state.checked)
		end
	end

	box.MouseButton1Click:Connect(toggle)
	label.MouseButton1Click:Connect(toggle)

	state.row = row
	return state
end

--[[
	A small pill used for diff types and statuses.
]]
function Components.badge(props: any): TextLabel
	local badge = Components.label({
		parent = props and props.parent,
		Name = (props and props.name) or "Badge",
		Size = (props and props.size) or UDim2.new(0, 92, 0, 18),
		Position = props and props.position,
		Text = (props and props.text) or "",
		TextSize = 11,
		TextXAlignment = Enum.TextXAlignment.Center,
		TextYAlignment = Enum.TextYAlignment.Center,
		bold = true,
		ClipsDescendants = true,
	})
	badge.BackgroundTransparency = 0
	Theme.bind(badge, "BackgroundColor3", (props and props.backgroundToken) or "Surface")
	Theme.bind(badge, "TextColor3", (props and props.token) or "Text")
	Components.padding(badge, 0, 6, 0, 6)
	Components.corner(badge, 3)
	return badge
end

--[[
	A 1px separator using the theme's separator color.
]]
function Components.divider(props: any)
	local line = Components.frame({
		parent = props and props.parent,
		Name = (props and props.name) or "Divider",
		Size = (props and props.size) or UDim2.new(1, 0, 0, 1),
		Position = props and props.position,
		LayoutOrder = props and props.layoutOrder,
		token = "Separator",
		transparency = 0,
	})
	return line
end

--[[
	A section header, laid out the way Studio groups parts of its own panels: an
	11px uppercase caption over a 1px separator.

	`onClick` makes the caption clickable (collapsible sections) and
	`actionText`/`onAction` add the link-coloured inline action Studio uses for
	"Clear", "Reset", ... Returns `header, title` so callers can update the
	caption (for example to swap a collapse caret).
]]
function Components.sectionHeader(props: any)
	local header = Components.frame({
		parent = props and props.parent,
		Name = (props and props.name) or "Section",
		Size = (props and props.size) or UDim2.new(1, 0, 0, 22),
		Position = props and props.position,
		LayoutOrder = props and props.layoutOrder,
	})

	local title
	if props and props.onClick then
		title = new("TextButton", header) :: TextButton
		title.AutoButtonColor = false
		title.MouseButton1Click:Connect(props.onClick)
	else
		title = new("TextLabel", header) :: TextLabel
	end
	title.Name = "Title"
	title.BackgroundTransparency = 1
	title.BorderSizePixel = 0
	title.Font = STUDIO_FONT_BOLD
	title.TextSize = 11
	title.TextXAlignment = Enum.TextXAlignment.Left
	title.TextYAlignment = Enum.TextYAlignment.Top
	title.Text = string.upper((props and props.text) or "")
	title.Size = UDim2.new(1, -60, 0, 14)
	title.Position = UDim2.new(0, 0, 0, 0)
	Theme.bind(title, "TextColor3", (props and props.token) or "DimmedText")

	if props and props.actionText then
		local action = new("TextButton", header) :: TextButton
		action.Name = "Action"
		action.BackgroundTransparency = 1
		action.BorderSizePixel = 0
		action.AutoButtonColor = false
		action.Font = STUDIO_FONT
		action.TextSize = 11
		action.TextXAlignment = Enum.TextXAlignment.Right
		action.TextYAlignment = Enum.TextYAlignment.Top
		action.Text = props.actionText
		action.Size = UDim2.new(0, 56, 0, 14)
		action.Position = UDim2.new(1, -56, 0, 0)

		local binding = Theme.bind(action, "TextColor3", "Link")
		action.MouseEnter:Connect(function()
			binding:setToken("BrightText")
		end)
		action.MouseLeave:Connect(function()
			binding:setToken("Link")
		end)
		if props.onAction then
			action.MouseButton1Click:Connect(props.onAction)
		end
	end

	Components.divider({
		parent = header,
		Name = "Rule",
		Position = UDim2.new(0, 0, 1, -1),
		Size = UDim2.new(1, 0, 0, 1),
	})

	return header, title
end

--[[
	A short label/value pair, used for the status grid.
]]
function Components.field(props: any)
	local row = Components.frame({
		parent = props and props.parent,
		Name = (props and props.name) or "Field",
		Size = (props and props.size) or UDim2.new(1, 0, 0, Components.ROW_HEIGHT),
		Position = props and props.position,
		LayoutOrder = props and props.layoutOrder,
	})

	Components.label({
		parent = row,
		Name = "Label",
		Size = UDim2.new(0, 92, 1, 0),
		Text = (props and props.label) or "",
		TextYAlignment = Enum.TextYAlignment.Center,
		token = "SubText",
	})

	local value = Components.label({
		parent = row,
		Name = "Value",
		Position = UDim2.new(0, 100, 0, 0),
		Size = UDim2.new(1, -100, 1, 0),
		Text = (props and props.value) or "—",
		TextYAlignment = Enum.TextYAlignment.Center,
		token = (props and props.token) or "Text",
		TextTruncate = Enum.TextTruncate.AtEnd,
	})
	return row, value
end

--[[
	A lazily-rendered scroller.

	Only the rows currently inside the ScrollingFrame's visible window (plus a
	small overscan) exist as instances. The window is derived from the frame's
	own size, and rows that leave the window are recycled instead of destroyed,
	so a 50 000 entry diff keeps a handful of frames alive instead of 50 000.
--]]
function Components.virtualList(props: any)
	local parent = props.parent
	local rowHeight = props.rowHeight or 40
	local spacing = props.spacing or 4
	local overscan = props.overscan or 3
	local stride = rowHeight + spacing
	local render = props.render
	local count = 0

	local scroll = new("ScrollingFrame", parent) :: ScrollingFrame
	scroll.Name = props.name or "VirtualList"
	scroll.BackgroundTransparency = 1
	scroll.BorderSizePixel = 0
	scroll.ClipsDescendants = true
	scroll.ScrollBarThickness = 6
	scroll.CanvasSize = UDim2.new(0, 0, 0, 0)
	scroll.AutomaticCanvasSize = Enum.AutomaticSize.None
	scroll.ElasticBehavior = Enum.ElasticBehavior.Never
	applyProps(scroll, props, { "Size", "Position", "AnchorPoint", "LayoutOrder" })
	Theme.bind(scroll, "ScrollBarImageColor3", "ScrollBar")

	local emptyLabel = Components.label({
		parent = scroll,
		Name = "Empty",
		Size = UDim2.new(1, 0, 0, 28),
		Position = UDim2.new(0, 0, 0, 12),
		Text = props.emptyText or "Nothing to show.",
		TextXAlignment = Enum.TextXAlignment.Center,
		token = "DimmedText",
	})
	emptyLabel.Visible = false

	local rows: { [number]: Frame } = {}
	local pool: { Frame } = {}
	local lastFirst, lastLast = -1, -1

	local function createRow(): Frame
		local row = new("Frame", scroll) :: Frame
		row.Name = "Row"
		row.BackgroundTransparency = 1
		row.BorderSizePixel = 0
		row.Size = UDim2.new(1, -8, 0, rowHeight)
		row.Visible = false
		return row
	end

	local function viewportHeight(): number
		local windowSize: Vector2 = (scroll :: any).AbsoluteWindowSize or Vector2.zero
		if windowSize.Y > 1 then
			return windowSize.Y
		end
		return scroll.AbsoluteSize.Y
	end

	local function dropRows()
		for index, row in pairs(rows) do
			rows[index] = nil
			row.Visible = false
			table.insert(pool, row)
		end
		lastFirst, lastLast = -1, -1
	end

	local function update()
		if count <= 0 then
			return
		end

		local first = math.max(1, math.floor(scroll.CanvasPosition.Y / stride) + 1 - overscan)
		local perWindow = math.ceil(viewportHeight() / stride) + 1 + overscan * 2
		local last = math.min(count, first + perWindow)

		if first == lastFirst and last == lastLast then
			return
		end
		lastFirst, lastLast = first, last

		-- Unload rows that scrolled out of the window.
		for index, row in pairs(rows) do
			if index < first or index > last then
				rows[index] = nil
				row.Visible = false
				table.insert(pool, row)
			end
		end

		-- Load the rows that scrolled into the window.
		for index = first, last do
			local row = rows[index]
			if not row then
				row = table.remove(pool)
				if not row then
					row = createRow()
				end
				row.Position = UDim2.new(0, 0, 0, (index - 1) * stride)
				row.Visible = true
				rows[index] = row
				Components.clear(row)
				render(row, index)
			end
		end
	end

	local list = {}
	list.frame = scroll

	function list.setCount(self, newCount: number)
		count = math.max(0, math.floor(newCount))
		scroll.CanvasSize = UDim2.new(0, 0, 0, math.max(0, count * stride - spacing))
		dropRows()
		emptyLabel.Visible = count == 0
		if count > 0 then
			update()
		end
	end

	function list.scrollTo(self, index: number)
		local clamped = math.clamp(index, 1, math.max(1, count))
		scroll.CanvasPosition = Vector2.new(0, (clamped - 1) * stride)
		update()
	end

	scroll:GetPropertyChangedSignal("CanvasPosition"):Connect(update)
	scroll:GetPropertyChangedSignal("AbsoluteWindowSize"):Connect(update)
	scroll:GetPropertyChangedSignal("AbsoluteSize"):Connect(update)

	return list
end

return Components
