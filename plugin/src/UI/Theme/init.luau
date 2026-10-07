--!strict
--[[
	Theme
	The single source of truth for every color the plugin draws.

	No palette is hardcoded here: each semantic token is resolved at draw time
	from the Studio theme the user actually has selected
	(`settings().Studio.Theme:GetColor`), so Rovue follows Studio's light/dark and
	custom themes. Elements registered with `Theme.bind` are recolored
	automatically when the user switches theme (`Studio.ThemeChanged`).
--]]

local Theme = {}

local styleGuide = Enum.StudioStyleGuideColor
local styleModifier = Enum.StudioStyleGuideModifier

-- Last-resort color used only if the Studio theme API is unavailable. It is a
-- neutral gray so text stays legible on both light and dark backgrounds.
local NEUTRAL = Color3.fromRGB(128, 128, 128)

export type TokenSpec = {
	base: Enum.StudioStyleGuideColor,
	hover: Enum.StudioStyleGuideColor?,
	pressed: Enum.StudioStyleGuideColor?,
	selected: Enum.StudioStyleGuideColor?,
}

--[[
	Semantic token -> Studio style guide color.

	Tokens are named after their role in the UI, not after a color. Interactive
	states reuse the same style guide item through Studio's own modifiers, so a
	button looks exactly like a Studio button in every theme.
--]]
local TOKENS: { [string]: TokenSpec } = {
	-- Surfaces.
	Window = { base = styleGuide.MainBackground },
	Header = { base = styleGuide.Titlebar },
	HeaderText = { base = styleGuide.TitlebarText },
	Surface = { base = styleGuide.Dropdown },
	SurfaceAlt = { base = styleGuide.InputFieldBackground },
	Section = { base = styleGuide.HeaderSection },
	Border = { base = styleGuide.Border },
	Separator = { base = styleGuide.Separator },
	Shadow = { base = styleGuide.DropShadow },
	Item = { base = styleGuide.TableItem },
	StatusBar = { base = styleGuide.StatusBar },

	-- Text.
	Text = { base = styleGuide.MainText },
	SubText = { base = styleGuide.SubText },
	DimmedText = { base = styleGuide.DimmedText },
	BrightText = { base = styleGuide.BrightText },
	Link = { base = styleGuide.LinkText },

	-- States (the exact colors Studio uses for these roles).
	Success = { base = styleGuide.DiffTextAddition },
	SuccessBackground = { base = styleGuide.DiffTextAdditionBackground },
	Danger = { base = styleGuide.DiffTextDeletion },
	DangerBackground = { base = styleGuide.DiffTextDeletionBackground },
	Warning = { base = styleGuide.WarningText },
	WarningBackground = { base = styleGuide.InfoBarWarningBackground },
	Info = { base = styleGuide.InfoText },
	Accent = { base = styleGuide.FilterButtonAccent },

	-- Diff-specific roles.
	DiffPath = { base = styleGuide.DiffFilePathText },
	DiffPathBackground = { base = styleGuide.DiffFilePathBackground },
	DiffPathBorder = { base = styleGuide.DiffFilePathBorder },
	DiffLineNumber = { base = styleGuide.DiffLineNum },

	-- Interactive.
	Button = { base = styleGuide.Button },
	ButtonText = { base = styleGuide.ButtonText },
	ButtonBorder = { base = styleGuide.ButtonBorder },
	Primary = { base = styleGuide.DialogMainButton },
	PrimaryText = { base = styleGuide.DialogMainButtonText },
	DialogButton = { base = styleGuide.DialogButton },
	DialogButtonText = { base = styleGuide.DialogButtonText },
	DialogButtonBorder = { base = styleGuide.DialogButtonBorder },
	Chip = {
		base = styleGuide.FilterButtonDefault,
		hover = styleGuide.FilterButtonHover,
		pressed = styleGuide.FilterButtonChecked,
		selected = styleGuide.FilterButtonChecked,
	},
	ChipText = { base = styleGuide.MainText },
	ChipBorder = { base = styleGuide.FilterButtonBorder },

	-- Form controls.
	Input = { base = styleGuide.InputFieldBackground },
	InputBorder = { base = styleGuide.InputFieldBorder },
	InputText = { base = styleGuide.MainText },
	InputPlaceholder = { base = styleGuide.DimmedText },
	Check = { base = styleGuide.CheckedFieldBackground },
	CheckBorder = { base = styleGuide.CheckedFieldBorder },
	CheckIndicator = { base = styleGuide.CheckedFieldIndicator },

	-- Scrolling.
	ScrollBar = { base = styleGuide.ScrollBar },
	ScrollBarTrack = { base = styleGuide.ScrollBarBackground },
}

local studioCache: any = nil
local bindings: { [Instance]: { Binding } } = {}
local watched = false

local MODIFIER_FOR_STATE: { [string]: Enum.StudioStyleGuideModifier } = {
	Default = styleModifier.Default,
	Hover = styleModifier.Hover,
	Pressed = styleModifier.Pressed,
	Selected = styleModifier.Selected,
	Disabled = styleModifier.Disabled,
}

local function studio(): any
	if studioCache == nil then
		local ok, value = pcall(function()
			return (settings() :: any).Studio
		end)
		studioCache = if ok then value else false
	end
	return if studioCache == false then nil else studioCache
end

local function getColor(item: Enum.StudioStyleGuideColor, modifier: Enum.StudioStyleGuideModifier): Color3
	local host = studio()
	if host then
		local ok, color = pcall(function()
			return host.Theme:GetColor(item, modifier)
		end)
		if ok and typeof(color) == "Color3" then
			return color
		end
	end
	return NEUTRAL
end

local function resolve(spec: TokenSpec, state: string?): Color3
	if state == "Hover" and spec.hover then
		return getColor(spec.hover, styleModifier.Default)
	end
	if state == "Pressed" and spec.pressed then
		return getColor(spec.pressed, styleModifier.Default)
	end
	if state == "Selected" and spec.selected then
		return getColor(spec.selected, styleModifier.Default)
	end
	return getColor(spec.base, MODIFIER_FOR_STATE[state or "Default"] or styleModifier.Default)
end

--[[
	Returns the Color3 a token currently resolves to.
	`state` is one of Default, Hover, Pressed, Selected, Disabled.
]]
function Theme.color(token: string, state: string?): Color3
	local spec = TOKENS[token]
	if not spec then
		warn(string.format("[Rovue Theme] Unknown color token '%s'", tostring(token)))
		return NEUTRAL
	end
	return resolve(spec, state)
end

--[[
	A live link between one object property and one token. `:setState` lets
	interactive components follow Studio's hover/pressed modifiers while still
	being repainted on theme change.
--]]
export type Binding = {
	target: Instance,
	property: string,
	token: string,
	state: string?,
	setState: (self: Binding, state: string?) -> (),
	setToken: (self: Binding, token: string) -> (),
}

local BindingApi = {}

function BindingApi:setState(state: string?)
	self.state = state
	Theme.apply(self)
end

function BindingApi:setToken(token: string)
	self.token = token
	Theme.apply(self)
end

BindingApi.__index = BindingApi

--[[
	Paints one property of one object from a token and keeps it in sync with the
	active theme.
]]
function Theme.bind(target: Instance, property: string, token: string, state: string?): Binding
	local list = bindings[target]
	if not list then
		list = {}
		bindings[target] = list
		target.Destroying:Once(function()
			bindings[target] = nil
		end)
	end

	local binding: Binding = setmetatable({
		target = target,
		property = property,
		token = token,
		state = state,
	}, BindingApi) :: any

	table.insert(list, binding)
	Theme.apply(binding)
	return binding
end

--[[
	Repaints a single binding with the current Studio theme.
]]
function Theme.apply(binding: Binding)
	local ok = pcall(function()
		(binding.target :: any)[binding.property] = Theme.color(binding.token, binding.state)
	end)
	if not ok then
		warn(
			string.format(
				"[Rovue Theme] Could not set '%s' from token '%s'",
				binding.property,
				binding.token
			)
		)
	end
end

--[[
	Repaints every registered element with the current Studio theme. Called
	automatically on `Studio.ThemeChanged`.
]]
function Theme.refresh()
	for _, list in pairs(bindings) do
		for _, binding in ipairs(list) do
			Theme.apply(binding)
		end
	end
end

--[[
	Starts listening for Studio theme changes. Safe to call multiple times.
]]
function Theme.watch()
	if watched then
		return
	end
	watched = true

	local host = studio()
	if not host then
		return
	end

	local ok = pcall(function()
		host.ThemeChanged:Connect(function()
			Theme.refresh()
		end)
	end)
	if not ok then
		warn("[Rovue Theme] Studio.ThemeChanged is unavailable; theme changes will not be live")
	end
end

return Theme
