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

--[[
	Last-resort palette.

	These values are only used if the Studio theme API is unavailable, which
	happens on very old Studio builds or outside of Studio entirely. There is one
	value *per role*, never a single gray shared by everything: an API failure
	used to flatten the whole plugin into #808080, which made an outage look like
	a design decision. These are a faithful dark-theme copy of the same roles, so
	the plugin degrades to "plain dark Studio" instead of turning monochrome.

	`Theme.audit` (checked once at load, below) keeps the two tables honest: a
	declared token without an entry here would silently fall through to NEUTRAL,
	which is the one thing this table exists to prevent.
--]]
local FALLBACK: { [string]: Color3 } = {
	Window = Color3.fromRGB(46, 46, 46),
	Header = Color3.fromRGB(53, 53, 53),
	HeaderText = Color3.fromRGB(229, 229, 229),
	-- `Dropdown` is an inset menu color, barely lighter than the window: a card
	-- painted with it disappears into the background it is supposed to lift out
	-- of. `HeaderSection` is the raised tone Studio uses for grouped content.
	Surface = Color3.fromRGB(43, 43, 43),
	Card = Color3.fromRGB(51, 51, 51),
	SurfaceAlt = Color3.fromRGB(37, 37, 37),
	Section = Color3.fromRGB(51, 51, 51),
	Border = Color3.fromRGB(34, 34, 34),
	Separator = Color3.fromRGB(34, 34, 34),
	Item = Color3.fromRGB(51, 51, 51),
	StatusBar = Color3.fromRGB(43, 43, 43),

	Text = Color3.fromRGB(204, 204, 204),
	SubText = Color3.fromRGB(170, 170, 170),
	DimmedText = Color3.fromRGB(102, 102, 102),
	BrightText = Color3.fromRGB(229, 229, 229),
	Link = Color3.fromRGB(53, 181, 255),

	Success = Color3.fromRGB(57, 197, 130),
	SuccessBackground = Color3.fromRGB(23, 53, 31),
	Danger = Color3.fromRGB(255, 68, 68),
	DangerBackground = Color3.fromRGB(60, 23, 23),
	DiffDeletion = Color3.fromRGB(255, 68, 68),
	Warning = Color3.fromRGB(255, 142, 60),
	WarningBackground = Color3.fromRGB(74, 52, 23),
	WarningBarBackground = Color3.fromRGB(74, 52, 23),
	WarningBarText = Color3.fromRGB(255, 142, 60),
	Info = Color3.fromRGB(122, 178, 224),
	Accent = Color3.fromRGB(53, 181, 255),
	AccentRule = Color3.fromRGB(53, 181, 255),

	DiffPath = Color3.fromRGB(204, 204, 204),
	DiffPathBackground = Color3.fromRGB(46, 46, 46),
	DiffPathBorder = Color3.fromRGB(58, 58, 58),
	DiffLineNumber = Color3.fromRGB(102, 102, 102),

	Button = Color3.fromRGB(60, 60, 60),
	ButtonText = Color3.fromRGB(204, 204, 204),
	ButtonBorder = Color3.fromRGB(42, 42, 42),
	Primary = Color3.fromRGB(0, 162, 255),
	PrimaryText = Color3.fromRGB(255, 255, 255),
	DialogButton = Color3.fromRGB(60, 60, 60),
	DialogButtonText = Color3.fromRGB(204, 204, 204),
	DialogButtonBorder = Color3.fromRGB(42, 42, 42),
	Chip = Color3.fromRGB(60, 60, 60),
	ChipText = Color3.fromRGB(204, 204, 204),
	ChipBorder = Color3.fromRGB(42, 42, 42),

	Input = Color3.fromRGB(37, 37, 37),
	InputBorder = Color3.fromRGB(26, 26, 26),
	InputText = Color3.fromRGB(204, 204, 204),
	InputPlaceholder = Color3.fromRGB(102, 102, 102),
	Check = Color3.fromRGB(43, 43, 43),
	CheckBorder = Color3.fromRGB(26, 26, 26),
	CheckIndicator = Color3.fromRGB(53, 181, 255),
	RowHover = Color3.fromRGB(64, 64, 64),

	ScrollBar = Color3.fromRGB(56, 56, 56),
	ScrollBarTrack = Color3.fromRGB(41, 41, 41),

	-- Reserved: Studio does not project a shadow on a plugin panel, so surfaces
	-- separate with `Border`. Kept only so nobody reaches for it by accident.
	Shadow = Color3.fromRGB(0, 0, 0),
}

-- A readable gray for a token nobody thought about: better a wrong hue than a
-- crash or an invisible element. Nothing declared in `TOKENS` may land here —
-- `Theme.audit` exists to prove that.
local NEUTRAL = Color3.fromRGB(128, 128, 128)

local function fallbackFor(token: string): Color3
	return FALLBACK[token] or NEUTRAL
end

export type TokenSpec = {
	base: Enum.StudioStyleGuideColor?,
	-- For the few roles the style guide cannot express (see `Success`): a fixed
	-- value that wins over `base` and does not follow the theme.
	fixed: Color3?,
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
	-- `Dropdown` is what Studio paints dropdown menus with: an *inset* tone, only
	-- a few values away from the window background. Using it for a raised card
	-- made the connection card sink into the panel instead of lifting out of it,
	-- so cards get `HeaderSection`, the tone Studio uses for grouped content.
	Surface = { base = styleGuide.Dropdown },
	Card = { base = styleGuide.HeaderSection },
	SurfaceAlt = { base = styleGuide.InputFieldBackground },
	Section = { base = styleGuide.HeaderSection },
	Border = { base = styleGuide.Border },
	Separator = { base = styleGuide.Separator },
	-- Reserved. Studio does not cast a shadow on a plugin panel; see the table
	-- above. Declared so that reaching for it is a deliberate mistake.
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
	--
	-- `StudioStyleGuideColor` has no success member, and the diff roles are a
	-- trap: `DiffTextAddition` is documented as "the text color of added lines
	-- in the diff view" and resolves to #CCCCCC — the same neutral as
	-- `MainText`. Painting "it worked" with it made the +, the 2px state rule and
	-- the connected dot read as body text, i.e. grey.
	--
	-- Studio's own UI takes success from Foundation (`Color.System.Success`,
	-- #39C582), which is the same value in the light and the dark theme, so a
	-- fixed colour is exact in both. Foundation is an internal package with no
	-- public accessor: this hex is the only faithful way to reach it.
	Success = { fixed = Color3.fromRGB(57, 197, 130) },
	SuccessBackground = { base = styleGuide.DiffTextAdditionBackground },
	Danger = { base = styleGuide.ErrorText },
	DangerBackground = { base = styleGuide.DiffTextDeletionBackground },
	DiffDeletion = { base = styleGuide.DiffTextDeletion },
	Warning = { base = styleGuide.WarningText },
	WarningBackground = { base = styleGuide.InfoBarWarningBackground },
	WarningBarBackground = { base = styleGuide.InfoBarWarningBackground },
	WarningBarText = { base = styleGuide.InfoBarWarningText },
	Info = { base = styleGuide.InfoText },
	Accent = { base = styleGuide.FilterButtonAccent },
	AccentRule = { base = styleGuide.FilterButtonAccent },
	-- `Highlight` does not exist in the style guide; `Midlight` is what Studio
	-- paints the row under the pointer with.
	RowHover = { base = styleGuide.Midlight, hover = styleGuide.Midlight },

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
	ChipBorder = { base = styleGuide.FilterButtonBorder, selected = styleGuide.FilterButtonBorderAlt },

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

--[[
	Declared tokens that have no dark-theme fallback.

	A non-empty result is a bug in this file rather than a runtime condition: it
	means a token would silently fall through to the single neutral gray, which is
	the failure mode the per-role `FALLBACK` table exists to prevent. Reported once
	when the module loads, and available on demand for tests.
]]
function Theme.audit(): { string }
	local missing: { string } = {}
	for token in pairs(TOKENS) do
		if FALLBACK[token] == nil then
			table.insert(missing, token)
		end
	end
	table.sort(missing)
	return missing
end

do
	local missing = Theme.audit()
	if #missing > 0 then
		warn(
			string.format(
				"[Rovue Theme] Token(s) with no dark-theme fallback: %s",
				table.concat(missing, ", ")
			)
		)
	end
end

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

local function getColor(item: Enum.StudioStyleGuideColor, modifier: Enum.StudioStyleGuideModifier, token: string): Color3
	local host = studio()
	if host then
		local ok, color = pcall(function()
			return host.Theme:GetColor(item, modifier)
		end)
		if ok and typeof(color) == "Color3" then
			return color
		end
	end
	return fallbackFor(token)
end

local function resolve(spec: TokenSpec, state: string?, token: string): Color3
	if spec.fixed then
		return spec.fixed
	end
	if state == "Hover" and spec.hover then
		return getColor(spec.hover, styleModifier.Default, token)
	end
	if state == "Pressed" and spec.pressed then
		return getColor(spec.pressed, styleModifier.Default, token)
	end
	if state == "Selected" and spec.selected then
		return getColor(spec.selected, styleModifier.Default, token)
	end
	local base = spec.base
	if not base then
		return fallbackFor(token)
	end
	return getColor(base, MODIFIER_FOR_STATE[state or "Default"] or styleModifier.Default, token)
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
	return resolve(spec, state, token)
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
