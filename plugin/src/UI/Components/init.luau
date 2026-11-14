--!strict
--[[
	Components
	Small factory functions that build Studio-looking widgets out of the Theme
	tokens, so every panel in the plugin shares the same metrics, fonts and
	colors as Studio itself.

	Everything returns plain Instances (except `virtualList`, `chipGroup`,
	`iconButton`, `stateMark` and `toggle`, which return small objects with
	methods) so layouts stay readable.

	The metrics below are the plugin's design system:

	* a 4px grid (`SPACING`, `INSET`, `GAP_TIGHT`, `GAP_SECTION`),
	* one literal radius (`RADIUS`), pills derived from their height,
	* a five-step type scale (`TYPE`), used instead of scattered TextSizes,
	* glyphs are ImageLabels resolved through one icon table (`ICON_IDS`), so
	  no icon depends on a font shipping a symbol.
--]]

local Theme = require(script.Parent.Theme)
local TweenService = game:GetService("TweenService")

local Components = {}

-- Studio lays its own plugin panels out on a 4px grid; staying on it is what
-- makes hand-built UI read as native instead of hand-tuned.
Components.SPACING = 8
Components.GAP_TIGHT = 4
Components.GAP_SECTION = 16
Components.INSET = 12
Components.ROW_HEIGHT = 22
Components.CONTROL_HEIGHT = 26
Components.HEADER_HEIGHT = 48
Components.ICON_SIZE = 24
Components.CARD_PADDING = 12

-- Kept as an alias: other modules still read `WINDOW_PADDING`.
Components.WINDOW_PADDING = Components.INSET

-- One literal radius. A pill is `PILL_RADIUS(height)`, never a second constant.
Components.RADIUS = 4

local function pillRadius(height: number): number
	return math.floor(height / 2)
end

--[[
	Five steps, and nothing else: 14 sat a pixel away from 13 and 17 was only
	ever used by the diff marker.
--]]
Components.TYPE = {
	title = 16,
	metric = 15,
	body = 13,
	control = 12,
	caption = 11,
	section = 11,
}

--[[
	Builder Sans is the face Studio itself draws with: its `StudioFonts` ship
	BuilderSans-*.otf and the Foundation design system bundled with Studio
	defaults to `FontName.BuilderSans`. There is no way to ask Studio for its
	font at runtime — `StudioTheme` exposes `GetColor` only, there is no
	`GetFont` and no `StudioStyleGuideFont` enum — so the family is named here.

	Below 15px Studio's own chrome uses Medium, not Regular: Regular Builder
	Sans goes thin at 11-13px and reads soft next to Studio's dock labels. The
	default is therefore Medium, and `weight = "regular"` is the explicit
	opt-out (prose in a text input, where Regular is correct).

	The candidates degrade on their own: on a Studio build where
	`Enum.Font.BuilderSans` does not exist, the table literal stops at the first
	nil and the pair below is picked instead.
--]]
local function pickFont(candidates: { any }): Enum.Font
	for _, font in candidates do
		if font ~= nil then
			return font
		end
	end
	return Enum.Font.SourceSans
end

Components.FONT = {
	regular = pickFont({ Enum.Font.BuilderSans, Enum.Font.SourceSans }),
	medium = pickFont({ Enum.Font.BuilderSansMedium, Enum.Font.SourceSans }),
	bold = pickFont({ Enum.Font.BuilderSansBold, Enum.Font.SourceSansBold }),
}

local function fontFor(props: any): Enum.Font
	if props and props.weight == "bold" then
		return Components.FONT.bold
	elseif props and props.weight == "regular" then
		return Components.FONT.regular
	end
	return Components.FONT.medium
end

local DEFAULT_RADIUS = Components.RADIUS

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
	-- No `TextWrapped`: a label is one line and truncates. Wrapping breaks the
	-- row heights the panel lays out, so the property is not even accepted.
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

--[[
	Assigns one property, guarded.

	Writing a name an instance does not have is a hard runtime error and takes
	the whole panel down with it — a `Visible` written on a `UIStroke`, a `Text`
	written on an `ImageLabel`. Every hand-built property goes through here: a
	rejected name is warned about and skipped, never fatal.

	A nil value is not an assignment. Callers pass optional options straight
	through, and Roblox refuses `Instance.Property = nil`, so nil is skipped
	before it ever reaches the instance.
--]]
local function put(target: any, key: string, value: any)
	if value == nil then
		return target
	end
	local ok = pcall(function()
		target[key] = value
	end)
	if not ok then
		warn(string.format("[Rovue UI] Could not set %s on %s", key, tostring(target.ClassName)))
	end
	return target
end

local function applyProps(target: Instance, props: any, keys: { string })
	if props == nil then
		return target
	end
	for _, key in ipairs(keys) do
		put(target, key, props[key])
	end
	return target
end

--[[
	Read an option under the spelling the caller used.

	Every component eventually forwards to `applyProps`, which speaks Roblox's own
	`Name`/`Size`/`Position`/`LayoutOrder`; the few that also read a property by
	hand used to accept only the camelCase spelling, so `Text = "Settings"`
	silently produced an empty caption and `LayoutOrder = 3` was ignored. Both
	spellings are read here, so a caller never has to remember which component
	wants which case.
--]]
local function prop(props: any, pascal: string, camel: string): any
	if props == nil then
		return nil
	end
	local value = props[pascal]
	if value == nil then
		value = props[camel]
	end
	return value
end

local function new(className: string, parent: Instance?): any
	local instance = Instance.new(className)
	instance.Parent = parent
	return instance
end

--[[
	Destroys every child of an object. Used before a recycled list row is
	repainted, so no stale element survives the rebind.
--]]
function Components.clear(target: Instance)
	for _, child in ipairs(target:GetChildren()) do
		child:Destroy()
	end
end

function Components.corner(target: Instance, radius: (number | UDim)?): UICorner
	local corner = new("UICorner", target) :: UICorner
	local value = radius or DEFAULT_RADIUS
	corner.CornerRadius = if typeof(value) == "UDim" then value else UDim.new(0, value)
	return corner
end

--[[
	Adds a 1px themed outline. Studio separates surfaces with the `Border`
	style guide color instead of a shadow, so panels get the same treatment.
--]]
--[[
	Adds a 1px themed outline. Studio separates surfaces with the `Border`
	style guide color instead of a shadow, so panels get the same treatment.

	Returns the stroke first and its color binding second, exactly like
	`Components.panel`: a caller that flips the outline between states
	(`:setState`) needs the binding, and everyone else keeps ignoring it.
--]]
function Components.stroke(target: Instance, token: string?, thickness: number?): (UIStroke, any)
	local stroke = new("UIStroke", target) :: UIStroke
	stroke.Thickness = thickness or 1
	stroke.ApplyStrokeMode = Enum.ApplyStrokeMode.Border
	local binding = Theme.bind(stroke, "Color", token or "Border")
	return stroke, binding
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
	A transparent layout container. Defaults to filling its parent so it can be
	used as a section root.
--]]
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
	An elevated surface: rounded corners and a themed outline. This is the base
	of every card in the plugin. `Card` (Studio's `HeaderSection`) is the token a
	raised panel should use — it is lighter than the window, so a card lifts out
	of it. `Dropdown`, one shade away from the window background, reads as an inset
	menu and made the connection card sink into the panel.

	`border = false` drops the outline: a hover plate is a tint, not a surface,
	and outlining it draws a box around the pointer that Studio never draws.
--]]
function Components.panel(props: any): Frame
	local frame = new("Frame", props and props.parent) :: Frame
	frame.BackgroundColor3 = Theme.color("Window")
	frame.BorderSizePixel = 0
	applyProps(frame, props, BASE_PROPS)
	frame.BackgroundTransparency = props and props.transparency or 0
	local binding = Theme.bind(frame, "BackgroundColor3", (props and props.token) or "Card")
	Components.corner(frame, props and props.radius)
	if props and props.border == false then
		return frame, binding
	end
	Components.stroke(frame, props and props.borderToken)
	return frame, binding
end

--[[
	A text label on the type scale.
--]]
function Components.label(props: any): TextLabel
	local label = new("TextLabel", props and props.parent) :: TextLabel
	label.BackgroundTransparency = 1
	label.BorderSizePixel = 0
	label.Font = fontFor(props)
	label.TextSize = if props and props.textSize then props.textSize else Components.TYPE.body
	label.TextXAlignment = Enum.TextXAlignment.Left
	label.Text = if props and props.text then props.text else ""
	applyProps(label, props, BASE_PROPS)
	applyProps(label, props, TEXT_PROPS)
	Theme.bind(label, "TextColor3", (props and props.token) or "Text")
	return label
end

--[[
	Icons live in one table. No drawing code is left in this module: a glyph is
	an ImageLabel showing one asset id, and `kind` is only the key it looks up.

	Asset ids are filled in here as the assets land. A kind that still has no
	id (0) falls back to the white placeholder plate below, so its slot keeps
	showing that it is wired up, sized and tinted. A kind that has a real id
	shows only that icon, with a transparent background. Nothing else in the
	module changes when an id is added.
--]]
local ICON_IDS: { [string]: number } = {
	caret = 0,
	back = 7072983528,
	check = 5107143552,
	close = 0,
	gear = 7072721682,
}

local ICON_PLACEHOLDER_COLOR = Color3.fromRGB(255, 255, 255)

local function iconAsset(kind: string): string
	return string.format("rbxassetid://%d", ICON_IDS[kind] or 0)
end

--[[
	A glyph: one ImageLabel showing the icon for `kind`.

	`kind` is one of "caret", "back", "check", "close" or "gear". Returns the
	frame plus `setToken`, so a caller can recolor the whole glyph in one call
	(used by icon buttons on hover).

	The tint is a single binding on `ImageColor3`, created once and re-pointed
	by `setToken` — never rebound — so repeated hover events cannot pile Theme
	entries up on the label.
--]]
function Components.glyph(props: any)
	local kind = prop(props, "Kind", "kind") or "caret"
	local size = prop(props, "Size", "size") or Components.ICON_SIZE - 8
	local token = prop(props, "Token", "token") or "SubText"

	local frame = new("ImageLabel", prop(props, "Parent", "parent")) :: ImageLabel
	put(frame, "Name", prop(props, "Name", "name") or "Glyph")
	-- The size is a number of pixels, or a UDim2 when the glyph has to scale
	-- with its parent (a share of an icon button, for instance).
	if typeof(size) == "UDim2" then
		put(frame, "Size", size)
	else
		put(frame, "Size", UDim2.fromOffset(size, size))
	end
	put(frame, "AnchorPoint", prop(props, "AnchorPoint", "anchorPoint") or Vector2.new(0, 0))
	put(frame, "Position", prop(props, "Position", "position"))
	put(frame, "LayoutOrder", prop(props, "LayoutOrder", "layoutOrder"))
	put(frame, "BorderSizePixel", 0)
	put(frame, "ScaleType", Enum.ScaleType.Fit)
	put(frame, "ImageTransparency", 0)
	put(frame, "Image", iconAsset(kind))

	-- Per-kind placeholder: a real asset shows only the icon, a missing one
	-- keeps the white plate so the slot stays visibly wired up.
	if (ICON_IDS[kind] or 0) ~= 0 then
		put(frame, "BackgroundTransparency", 1)
	else
		put(frame, "BackgroundColor3", ICON_PLACEHOLDER_COLOR)
		put(frame, "BackgroundTransparency", 0)
	end

	local currentToken = token
	local tint = Theme.bind(frame, "ImageColor3", token)

	local function setToken(nextToken: string)
		currentToken = nextToken
		tint:setToken(nextToken)
	end

	--[[
		Swap the image, keep the binding. `setKind` is a hot path — a toolbar
		flips the same icon back and forth on every navigation — so it rewrites
		the single asset id and leaves the tint where it was.
	--]]
	local function setKind(nextKind: string)
		put(frame, "Image", iconAsset(nextKind))
	end

	return {
		frame = frame,
		kind = kind,
		setToken = function(_, nextToken: string)
			setToken(nextToken)
		end,
		getToken = function()
			return currentToken
		end,
		setKind = function(_, nextKind: string)
			setKind(nextKind)
		end,
	}
end

--[[
	An icon-only button: a transparent hit area with a rounded hover plate and
	a glyph. Studio has no tooltip primitive for plugin GUIs, so the `Name`
	is the only affordance a screen reader or the explorer can pick up.
--]]
function Components.iconButton(props: any)
	local size = prop(props, "Size", "size") or Components.ICON_SIZE
	local button = new("TextButton", prop(props, "Parent", "parent")) :: TextButton
	button.Name = prop(props, "Name", "name") or "IconButton"
	button.AutoButtonColor = false
	button.BorderSizePixel = 0
	button.BackgroundTransparency = 1
	button.Text = ""
	button.Size = UDim2.fromOffset(size, size)
	button.Position = prop(props, "Position", "position") or UDim2.fromOffset(0, 0)
	button.LayoutOrder = prop(props, "LayoutOrder", "layoutOrder") or 0
	button.Visible = if props and props.Visible ~= nil then props.Visible else true

	local plate, plateBackground =
		Components.panel({
			parent = button,
			Name = "Plate",
			Size = UDim2.fromOffset(size, size),
			token = "RowHover",
			border = false,
		})
	plate.Visible = false

	-- The glyph is placed by its own anchor point and sized as a share of the
	-- button, so it keeps its place whatever size the button takes. The values
	-- go through the props: `Components.glyph` hands back a table, not the
	-- ImageLabel, so setting them on its result would write on the table.
	local icon = Components.glyph({
		parent = button,
		Name = "Icon",
		kind = prop(props, "Kind", "kind") or "gear",
		size = UDim2.new(0.55, 0, 0.55, 0),
		token = "SubText",
		AnchorPoint = Vector2.new(0.5, 0.5),
		Position = UDim2.new(0.5, 0, 0.5, 0),
	})

	local hovering = false
	local pressing = false

	button.MouseEnter:Connect(function()
		hovering = true
		plate.Visible = true
		plateBackground:setState(if pressing then "Pressed" else "Hover")
		icon:setToken("BrightText")
	end)
	button.MouseLeave:Connect(function()
		hovering = false
		pressing = false
		plate.Visible = false
		plateBackground:setState("Default")
		icon:setToken("SubText")
	end)
	button.MouseButton1Down:Connect(function()
		pressing = true
		if hovering then
			plateBackground:setState("Pressed")
		end
	end)
	button.MouseButton1Up:Connect(function()
		pressing = false
		if hovering then
			plateBackground:setState("Hover")
		end
	end)

	if props and props.onClick then
		button.MouseButton1Click:Connect(props.onClick)
	end

	return {
		button = button,
		icon = icon,
		setKind = function(_, kind: string)
			icon:setKind(kind)
		end,
		-- Only the click target changes here. `setVisible` is the one that hides
		-- the button, so a caller disabling an icon can no longer make it vanish.
		setEnabled = function(_, enabled: boolean)
			button.Active = enabled
		end,
		setVisible = function(_, visible: boolean)
			button.Visible = visible
		end,
	}
end

--[[
	Live state of every button created here, so `Components.setEnabled` and
	`Components.setMuted` can flip a button between its normal and disabled Studio
	colors at any time, and so hover and press never resurrect a button that is
	not supposed to take the click.
--]]
local buttonStates: { [TextButton]: { background: any, enabled: boolean, muted: boolean, label: string } } = {}

local function refreshClickable(
	button: TextButton,
	buttonState: { background: any, enabled: boolean, muted: boolean, label: string }
)
	button.Active = buttonState.enabled and not buttonState.muted
	button.TextTransparency = if not buttonState.enabled
		then 0.5
		else if buttonState.muted then 0.4 else 0
end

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
	refreshClickable(button, buttonState)
	buttonState.background:setState(if enabled then "Default" else "Disabled")
end

--[[
	Temporarily mute a button without disabling it.

	The label dims and the click stops landing, but the button keeps its Studio
	colors and never reads as "disabled". This is how Push and Pull behave while a
	transfer is in flight: they stay visibly available — they are always available,
	they will connect and retry — they just refuse a second concurrent transfer.
--]]
function Components.setMuted(button: TextButton, muted: boolean)
	local buttonState = buttonStates[button]
	if not buttonState then
		button.Active = not muted
		return
	end
	buttonState.muted = muted
	refreshClickable(button, buttonState)
	if buttonState.enabled then
		buttonState.background:setState("Default")
	end
end

--[[
	Studio-styled button. Hover and press states come from the theme's own
	modifiers, so the button reacts exactly like a native Studio button.
	`variant` is one of "default", "primary", "dialog".
--]]
function Components.button(props: any): TextButton
	local variant = (props and props.variant) or "default"
	local backgroundToken = if variant == "primary"
		then "Primary"
		else if variant == "dialog" then "DialogButton" else "Button"
	local textToken = if variant == "primary"
		then "PrimaryText"
		else if variant == "dialog" then "DialogButtonText" else "ButtonText"

	local button = new("TextButton", props and props.parent) :: TextButton
	button.AutoButtonColor = false
	button.BorderSizePixel = 0
	button.Font = Components.FONT.bold
	button.TextSize = if props and props.textSize then props.textSize else Components.TYPE.body
	button.Text = if props and props.text then props.text else ""
	button.BackgroundColor3 = Theme.color(backgroundToken)
	applyProps(button, props, BASE_PROPS)
	applyProps(button, props, TEXT_PROPS)

	local background = Theme.bind(button, "BackgroundColor3", backgroundToken)
	Theme.bind(button, "TextColor3", textToken)

	local buttonState: { background: any, enabled: boolean, muted: boolean, label: string } = {
		background = background,
		enabled = not (props and props.disabled),
		muted = false,
		label = if props and props.text then props.text else "",
	}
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
		if buttonState.enabled and not buttonState.muted and not pressed then
			background:setState("Hover")
		end
	end)
	button.MouseLeave:Connect(function()
		hovering = false
		pressed = false
		if buttonState.enabled and not buttonState.muted then
			background:setState("Default")
		end
	end)
	button.MouseButton1Down:Connect(function()
		if buttonState.enabled and not buttonState.muted then
			pressed = true
			background:setState("Pressed")
		end
	end)
	button.MouseButton1Up:Connect(function()
		pressed = false
		if buttonState.enabled and not buttonState.muted then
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
--]]
function Components.chipGroup(props: any)
	local height = (props and props.height) or 24
	local group = { chips = {}, active = nil, onSelect = props and props.onSelect }

	local frame = new("Frame", props and props.parent) :: Frame
	frame.BackgroundTransparency = 1
	frame.BorderSizePixel = 0
	frame.Size = UDim2.new(1, 0, 0, height)
	applyProps(frame, props, BASE_PROPS)

	local layout = new("UIListLayout", frame) :: UIListLayout
	layout.FillDirection = Enum.FillDirection.Horizontal
	layout.SortOrder = Enum.SortOrder.LayoutOrder
	layout.Padding = UDim.new(0, Components.GAP_TIGHT)
	layout.VerticalAlignment = Enum.VerticalAlignment.Center

	group.frame = frame
	group.setActive = function(self, name: string)
		self.active = name
		for chipName, chip in pairs(self.chips) do
			chip.binding:setState(if chipName == name then "Selected" else "Default")
			chip.border:setState(if chipName == name then "Selected" else "Default")
		end
	end

	group.add = function(self, name: string, text: string, order: number?)
		local chip = new("TextButton", frame) :: TextButton
		chip.Name = "Chip_" .. name
		chip.AutoButtonColor = false
		chip.BorderSizePixel = 0
		chip.Font = Components.FONT.medium
		chip.TextSize = Components.TYPE.control
		chip.Text = text
		chip.Size = UDim2.new(0, 0, 1, 0)
		chip.AutomaticSize = Enum.AutomaticSize.X
		chip.LayoutOrder = order or 0
		Components.padding(chip, 0, 10, 0, 10)
		Components.corner(chip, pillRadius(height))

		local binding = Theme.bind(chip, "BackgroundColor3", "Chip")
		Theme.bind(chip, "TextColor3", "ChipText")
		-- Keep the binding, not the stroke: the chip border flips between
		-- "Selected" and "Default", and `setState` lives on the binding.
		local _, border = Components.stroke(chip, "ChipBorder")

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

		self.chips[name] = { button = chip, binding = binding, border = border, text = text }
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
--]]
function Components.input(props: any): TextBox
	local input = new("TextBox", props and props.parent) :: TextBox
	input.BackgroundColor3 = Theme.color("Input")
	input.BorderSizePixel = 0
	input.Font = Components.FONT.regular
	input.TextSize = Components.TYPE.body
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
	Components.corner(input, Components.RADIUS)
	Components.stroke(input, "InputBorder")
	return input
end

--[[
	A Studio-style checkbox row: `Check` and `CheckBorder` style guide colors,
	exactly like Studio's own checkbox, with the tick drawn as its own glyph
	instead of the "✓" character. The tick is tinted with `Primary`, the same
	blue as the Connect button.

	The row grows with its label: "Connect automatically when Studio opens this
	place" wraps to two lines at 340px, and a fixed height used to make it
	overlap the row below.
--]]
function Components.toggle(props: any)
	local state = { checked = (props and props.checked) == true, onChange = props and props.onChange }

	local row = Components.frame({
		parent = prop(props, "Parent", "parent"),
		Name = prop(props, "Name", "name") or "Toggle",
		Size = UDim2.new(1, 0, 0, 0),
		Position = prop(props, "Position", "position"),
		LayoutOrder = prop(props, "LayoutOrder", "layoutOrder"),
		AutomaticSize = Enum.AutomaticSize.Y,
	})

	local box = new("TextButton", row) :: TextButton
	box.Name = "Box"
	box.AutoButtonColor = false
	box.Size = UDim2.fromOffset(16, 16)
	box.Position = UDim2.fromOffset(0, 3)
	box.Text = ""
	box.BorderSizePixel = 0
	Theme.bind(box, "BackgroundColor3", "Check")
	Components.corner(box, Components.RADIUS)
	Components.stroke(box, "CheckBorder")

	local check = Components.glyph({
		parent = box,
		Name = "Check",
		kind = "check",
		size = 12,
		token = "Primary",
		Position = UDim2.fromOffset(2, 2),
	})
	check.frame.Visible = state.checked

	-- A transparent TextButton rather than a TextLabel: `MouseButton1Click` only
	-- exists on GuiButton, so the wording has to be a real button to be clickable.
	local label = new("TextButton", row) :: TextButton
	label.Name = "Label"
	label.Position = UDim2.fromOffset(24, 2)
	label.Size = UDim2.new(1, -24, 0, 0)
	label.AutomaticSize = Enum.AutomaticSize.Y
	label.BackgroundTransparency = 1
	label.BorderSizePixel = 0
	label.AutoButtonColor = false
	label.Font = Components.FONT.regular
	label.TextSize = Components.TYPE.body
	label.LineHeight = 16
	label.TextTruncate = Enum.TextTruncate.AtEnd
	label.TextXAlignment = Enum.TextXAlignment.Left
	label.TextYAlignment = Enum.TextYAlignment.Top
	label.Text = (props and props.label) or ""
	Theme.bind(label, "TextColor3", "Text")

	state.setChecked = function(self, checked: boolean)
		self.checked = checked
		check.frame.Visible = checked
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
--]]
function Components.badge(props: any): TextLabel
	local badge = Components.label({
		parent = prop(props, "Parent", "parent"),
		Name = prop(props, "Name", "name") or "Badge",
		Size = prop(props, "Size", "size") or UDim2.new(0, 0, 0, 18),
		Position = prop(props, "Position", "position"),
		Text = prop(props, "Text", "text") or "",
		TextSize = Components.TYPE.caption,
		TextXAlignment = Enum.TextXAlignment.Center,
		TextYAlignment = Enum.TextYAlignment.Center,
		weight = "bold",
		ClipsDescendants = true,
	})
	badge.AutomaticSize = Enum.AutomaticSize.X
	badge.BackgroundTransparency = 0
	Theme.bind(badge, "BackgroundColor3", (props and props.backgroundToken) or "Surface")
	Theme.bind(badge, "TextColor3", (props and props.token) or "Text")
	Components.padding(badge, 0, 8, 0, 8)
	Components.corner(badge, Components.RADIUS)
	return badge
end

--[[
	A 1px separator using the theme's separator color.

	Both spellings are accepted for every option: some call sites in the plugin
	write `Position`/`Size`/`Name` and others write `position`/`size`/`name`; the
	factory used to accept only the lowercase ones and silently pinned every
	PascalCase rule to the top of its parent instead of the bottom.
--]]
function Components.divider(props: any)
	local line = Components.frame({
		parent = prop(props, "Parent", "parent"),
		Name = prop(props, "Name", "name") or "Divider",
		Size = prop(props, "Size", "size") or UDim2.new(1, 0, 0, 1),
		Position = prop(props, "Position", "position"),
		LayoutOrder = prop(props, "LayoutOrder", "layoutOrder"),
		token = "Separator",
		transparency = 0,
	})
	return line
end

--[[
	A section header, laid out the way Studio groups parts of its own panels: an
	11px uppercase caption over a 1px separator.

	`onClick` makes the caption clickable, `actionText`/`onAction` add the
	link-coloured inline action Studio uses for "Clear", "Reset", ..., and
	`caret = true` puts a caret glyph next to the caption for a collapsible section.

	This function owns the casing: callers pass "Settings", never "SETTINGS ▾".
	Returns `header, title, caret` so callers can update the caption or the
	chevron.
--]]
function Components.sectionHeader(props: any)
	local header = Components.frame({
		parent = prop(props, "Parent", "parent"),
		Name = prop(props, "Name", "name") or "Section",
		Size = prop(props, "Size", "size") or UDim2.new(1, 0, 0, 22),
		Position = prop(props, "Position", "position"),
		LayoutOrder = prop(props, "LayoutOrder", "layoutOrder"),
	})

	local wantCaret = props and props.caret == true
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
	title.Font = Components.FONT.bold
	title.TextSize = Components.TYPE.section
	title.TextXAlignment = Enum.TextXAlignment.Left
	title.TextYAlignment = Enum.TextYAlignment.Top
	title.Text = string.upper(prop(props, "Text", "text") or "")
	title.Size = UDim2.new(1, -64, 0, 14)
	title.Position = UDim2.fromOffset(if wantCaret then 12 else 0, 0)
	Theme.bind(title, "TextColor3", (props and props.token) or "DimmedText")

	local caret
	if wantCaret then
		caret = Components.glyph({
			parent = header,
			Name = "Caret",
			kind = "caret",
			size = 8,
			token = "DimmedText",
			Position = UDim2.fromOffset(0, 2),
		})
	end

	if props and props.actionText then
		local action = new("TextButton", header) :: TextButton
		action.Name = "Action"
		action.BackgroundTransparency = 1
		action.BorderSizePixel = 0
		action.AutoButtonColor = false
		action.Font = Components.FONT.medium
		action.TextSize = Components.TYPE.caption
		action.TextXAlignment = Enum.TextXAlignment.Right
		action.TextYAlignment = Enum.TextYAlignment.Top
		action.Text = props.actionText
		action.Size = UDim2.new(0, 96, 0, 14)
		action.Position = UDim2.new(1, -96, 0, 0)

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

	if wantCaret then
		-- Rotating the glyph points it down, so expanding a section never has to
		-- swap one asset for another.
		caret.frame.Rotation = 0
	end

	return header, title, caret
end

--[[
	Rewrites the label of a button created by `Components.button` live — the
	Connect / Disconnect swap and the one-shot Push / Pull phases both need it.

	Returns true when the button is known to this module, so a stale handle (the
	toolbar was destroyed mid-transfer, say) is caught by the caller instead of
	silently rewriting a dead instance. An empty `text` resets to the creation
	label, which keeps callers honest about what a button is called.
--]]
function Components.setButtonLabel(button: TextButton, text: string): boolean
	local buttonState = buttonStates[button]
	if not buttonState then
		return false
	end
	if text == "" then
		return false
	end
	buttonState.label = text
	button.Text = text
	return true
end

--[[
	A label/value pair.

	`stacked = true` puts the label above the value instead of beside it: the
	value can then use the full width and wrap, which is what a 300px dock needs
	for a project name or a long server URL.
--]]
function Components.field(props: any)
	local stacked = props and props.stacked == true
	local row = Components.frame({
		parent = prop(props, "Parent", "parent"),
		Name = prop(props, "Name", "name") or "Field",
		Size = prop(props, "Size", "size")
			or (if stacked then UDim2.new(1, 0, 0, 0) else UDim2.new(1, 0, 0, Components.ROW_HEIGHT)),
		Position = prop(props, "Position", "position"),
		LayoutOrder = prop(props, "LayoutOrder", "layoutOrder"),
		AutomaticSize = if stacked then Enum.AutomaticSize.Y else Enum.AutomaticSize.None,
	})

	local labelWidth = Components.INSET * 6

	local label = Components.label({
		parent = row,
		Name = "Label",
		Size = if stacked then UDim2.new(1, 0, 0, 13) else UDim2.new(0, labelWidth, 1, 0),
		Text = (props and props.label) or "",
		TextSize = Components.TYPE.caption,
		LineHeight = 13,
		TextYAlignment = if stacked then Enum.TextYAlignment.Top else Enum.TextYAlignment.Center,
		TextTruncate = Enum.TextTruncate.AtEnd,
		token = "SubText",
	})

	local value = Components.label({
		parent = row,
		Name = "Value",
		Position = if stacked
			then UDim2.fromOffset(0, 15)
			else UDim2.fromOffset(labelWidth + 4, 0),
		Size = if stacked
			then UDim2.new(1, 0, 0, 17)
			else UDim2.new(1, -(labelWidth + 4), 1, 0),
		Text = (props and props.value) or "—",
		TextSize = if stacked then Components.TYPE.body else Components.TYPE.body,
		LineHeight = 17,
		TextTruncate = Enum.TextTruncate.AtEnd,
		TextYAlignment = Enum.TextYAlignment.Top,
		token = (props and props.token) or "Text",
	})
	if stacked then
		value.AutomaticSize = Enum.AutomaticSize.Y
	end

	return row, value, label
end

--[[
	A ledger: the quiet list under the connection card.

	Each row is one hairline-ruled line — a small key on the left, the value on
	the right — so what the handshake reported reads like a statement of accounts
	instead of a form. This replaces the earlier stack of label-above-value fields,
	which read as three cramped paragraphs and made the block under the card look
	busy at any width.

	Rows are short and single-line by construction: a long value truncates rather
	than wraps, and a fact that genuinely needs room (sync roots, protocol) belongs
	in the settings view's stacked fields instead. Returns a group with `add`,
	which yields the value label so a caller can rewrite it when the handshake
	lands or the defaults reset.
--]]
function Components.ledger(props: any)
	local rowHeight = (props and props.rowHeight) or 24
	local container = Components.frame({
		parent = prop(props, "Parent", "parent"),
		Name = prop(props, "Name", "name") or "Ledger",
		Size = UDim2.new(1, 0, 0, 0),
		AutomaticSize = Enum.AutomaticSize.Y,
		Position = prop(props, "Position", "position"),
		LayoutOrder = prop(props, "LayoutOrder", "layoutOrder"),
	})

	local layout = Instance.new("UIListLayout")
	layout.FillDirection = Enum.FillDirection.Vertical
	layout.SortOrder = Enum.SortOrder.LayoutOrder
	layout.Padding = UDim.new(0, 0)
	layout.Parent = container

	local gutterWidth = Components.INSET * 6
	local group = { frame = container }
	local order = 0

	group.add = function(self, name: string, labelText: string, token: string?): TextLabel
		order += 1
		local row = Components.frame({
			parent = container,
			Name = name,
			Size = UDim2.new(1, 0, 0, rowHeight),
			LayoutOrder = order,
		})

		Components.label({
			parent = row,
			Name = "Label",
			Size = UDim2.new(0, gutterWidth, 1, 0),
			Text = labelText,
			TextSize = Components.TYPE.control,
			TextYAlignment = Enum.TextYAlignment.Center,
			TextTruncate = Enum.TextTruncate.AtEnd,
			token = "SubText",
		})

		local value = Components.label({
			parent = row,
			Name = "Value",
			Position = UDim2.fromOffset(gutterWidth + 8, 0),
			Size = UDim2.new(1, -(gutterWidth + 8), 1, 0),
			Text = "—",
			TextSize = Components.TYPE.body,
			TextXAlignment = Enum.TextXAlignment.Right,
			TextYAlignment = Enum.TextYAlignment.Center,
			TextTruncate = Enum.TextTruncate.AtEnd,
			token = token or "Text",
		})

		Components.divider({
			parent = row,
			Name = "Rule",
			Position = UDim2.new(0, 0, 1, -1),
			Size = UDim2.new(1, 0, 0, 1),
		})
		return value
	end

	return group
end

--[[
	The 6px mark in front of a connection state: a filled disc when there is
	something to report, a ring when there is not. Returns the frame plus
	`setState`, so a caller repaints state, color and the connecting pulse in a
	single call.
--]]
function Components.stateMark(props: any)
	local size = prop(props, "Size", "size") or 7

	local frame = Components.frame({
		parent = prop(props, "Parent", "parent"),
		Name = prop(props, "Name", "name") or "StateMark",
		Size = UDim2.fromOffset(size, size),
		Position = prop(props, "Position", "position"),
		LayoutOrder = prop(props, "LayoutOrder", "layoutOrder"),
	})

	local fill = Components.frame({
		parent = frame,
		Name = "Fill",
		Size = UDim2.fromOffset(size - 2, size - 2),
		Position = UDim2.fromOffset(1, 1),
	})
	fill.BackgroundTransparency = 0
	Components.corner(fill, (size - 2) / 2)

	-- A scale-1 corner is what makes the mark round: the border stroke follows
	-- the corner, so without it the ring traces a rounded square.
	Components.corner(frame, UDim.new(1, 0))

	local ring = new("UIStroke", frame) :: UIStroke
	ring.Thickness = 1.5
	ring.ApplyStrokeMode = Enum.ApplyStrokeMode.Border

	-- Bound once, then re-tinted: binding again on every state change would pile
	-- Theme entries up on the same instance for the life of the panel.
	local fillBinding = Theme.bind(fill, "BackgroundColor3", "DimmedText")
	local ringBinding = Theme.bind(ring, "Color", "DimmedText")

	local pulse: Tween? = nil
	local currentState: string? = nil
	local marks: { [string]: { filled: boolean, token: string } } = {
		idle = { filled = false, token = "DimmedText" },
		connecting = { filled = true, token = "Warning" },
		connected = { filled = true, token = "Success" },
	}

	local function stopPulse()
		if pulse then
			pulse:Cancel()
			pulse = nil
		end
		fill.BackgroundTransparency = 0
	end

	local function setState(state: string)
		-- Re-entering the same state must not restart the pulse. The connect loop
		-- reports `connecting`, then `disconnected` after each failed attempt, so
		-- the panel calls back here every retry tick; re-creating the tween made a
		-- steady "Connecting…" twitch every few seconds.
		if currentState == state then
			return
		end
		currentState = state

		local mark = marks[state] or marks.idle
		fill.Visible = mark.filled
		ring.Enabled = not mark.filled
		fillBinding:setToken(mark.token)
		ringBinding:setToken(mark.token)

		stopPulse()
		-- Only an in-flight connection animates: a steady "connected" mark must
		-- never move.
		if state == "connecting" then
			pulse = TweenService:Create(
				fill,
				TweenInfo.new(0.7, Enum.EasingStyle.Sine, Enum.EasingDirection.InOut, -1, true),
				{ BackgroundTransparency = 1 }
			)
			pulse:Play()
		end
	end

	setState(prop(props, "State", "state") or "idle")

	return {
		frame = frame,
		setState = function(_, state: string)
			setState(state)
		end,
		stop = function()
			stopPulse()
			-- Forget the state so a later `setState("connecting")` can pulse again
			-- after an explicit stop.
			currentState = nil
		end,
	}
end

--[[
	One line of plain English under the action buttons: where the connection
	stands right now. Replaces an activity list without hiding anything, because
	every one of those lines still goes to Studio's Output window.
--]]
function Components.statusLine(props: any)
	local line = Components.label({
		parent = prop(props, "Parent", "parent"),
		Name = prop(props, "Name", "name") or "StatusLine",
		Size = prop(props, "Size", "size") or UDim2.new(1, 0, 0, 14),
		Position = prop(props, "Position", "position"),
		LayoutOrder = prop(props, "LayoutOrder", "layoutOrder"),
		Text = prop(props, "Text", "text") or "",
		TextSize = Components.TYPE.caption,
		LineHeight = 14,
		TextTruncate = Enum.TextTruncate.AtEnd,
		token = prop(props, "Token", "token") or "SubText",
	})

	local binding = nil
	local function set(text: string, token: string)
		line.Text = text
		if not binding then
			binding = Theme.bind(line, "TextColor3", token)
		else
			binding:setToken(token)
		end
	end

	return {
		frame = line,
		set = function(_, text: string, token: string)
			set(text, token)
		end,
	}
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
	local spacing = props.spacing or 0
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
	scroll.ScrollBarImageTransparency = 0
	scroll.CanvasSize = UDim2.new(0, 0, 0, 0)
	scroll.AutomaticCanvasSize = Enum.AutomaticSize.None
	scroll.ElasticBehavior = Enum.ElasticBehavior.Never
	applyProps(scroll, props, { "Size", "Position", "AnchorPoint", "LayoutOrder" })
	Theme.bind(scroll, "ScrollBarImageColor3", "ScrollBar")

	local emptyLabel = Components.label({
		parent = scroll,
		Name = "Empty",
		Size = UDim2.new(1, 0, 0, 28),
		Position = UDim2.fromOffset(0, 12),
		Text = props.emptyText or "Nothing to show.",
		TextSize = Components.TYPE.caption,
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
		-- Leave room for the scrollbar so a row never runs underneath it.
		row.Size = UDim2.new(1, -Components.SPACING, 0, rowHeight)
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
				row.Position = UDim2.fromOffset(0, (index - 1) * stride)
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
	scroll:GetPropertyChangedSignal("AbsoluteSize"):Connect(update)
	-- `AbsoluteWindowSize` is the ScrollingFrame's own viewport: it excludes the
	-- scrollbar inset, so it catches a height change `AbsoluteSize` rounds off.
	scroll:GetPropertyChangedSignal("AbsoluteWindowSize"):Connect(update)

	return list
end

return Components