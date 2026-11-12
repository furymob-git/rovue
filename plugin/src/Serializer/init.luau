--!strict
--[[
	Serializer
	Canonical Roblox value serialization for the Rovue sync protocol.

	Values use the same canonical strings as the disk format (`meta.yaml`), so a
	value round-trips between Studio, the wire, and the project files unchanged.
	Structured editors in VS Code emit the same canonical formats.
--]]

local PropertyRegistry = require(script.PropertyRegistry)

local Serializer = {}
Serializer.PropertyRegistry = PropertyRegistry

local function numberString(value: number): string
	return string.format("%g", value)
end

-- Value families that survive a file round-trip: Studio -> canonical string ->
-- meta.yaml -> build -> Studio. Everything else (unique ids, security bitsets,
-- binary handles, `DateTime`, `TweenInfo`, path editing state) has no rbx-dom
-- representation, so capturing it would put a string of the wrong type into
-- the project and silently vanish on the next build. Those stay display-only.
local ROUND_TRIPPABLE_TYPES: { [string]: boolean } = {
	boolean = true,
	number = true,
	string = true,
	Color3 = true,
	Color3uint8 = true,
	BrickColor = true,
	Vector2 = true,
	Vector2int16 = true,
	Vector3 = true,
	Vector3int16 = true,
	UDim = true,
	UDim2 = true,
	CFrame = true,
	Rect = true,
	Ray = true,
	Region3 = true,
	Region3int16 = true,
	NumberRange = true,
	NumberSequence = true,
	ColorSequence = true,
	PhysicalProperties = true,
	Faces = true,
	Axes = true,
	Font = true,
	Instance = true,
	EnumItem = true,
	Content = true,
	ContentId = true,
}

function Serializer.isRoundTrippable(value: any): boolean
	return ROUND_TRIPPABLE_TYPES[typeof(value)] == true
end

local function serializeContent(value: any): string
	local uri: any = nil
	pcall(function()
		uri = value.Uri
	end)
	if uri == nil then
		pcall(function()
			uri = value.Value
		end)
	end
	if uri == nil then
		return ""
	end
	return tostring(uri)
end

local function serializeSequence(value: any, isColor: boolean): string
	local keypoints = value.Keypoints or value.keypoints
	if type(keypoints) ~= "table" then
		return ""
	end

	local result = {}
	for _, keypoint in ipairs(keypoints) do
		local time = numberString(keypoint.Time or keypoint.time or 0)
		if isColor then
			local color = keypoint.Value or keypoint.value or keypoint.Color or keypoint.color
			table.insert(result, time .. " " .. Serializer.serializeValue(color))
		else
			local itemValue = keypoint.Value or keypoint.value or 0
			local envelope = keypoint.Envelope or keypoint.envelope or 0
			table.insert(result, time .. " " .. numberString(itemValue) .. " " .. numberString(envelope))
		end
	end
	return table.concat(result, ";")
end

local function numberParts(value: any): { number }
	if type(value) == "table" then
		local result = {}
		for _, item in ipairs(value) do
			table.insert(result, tonumber(item) or 0)
		end
		return result
	end

	local text = tostring(value or "")
	text = string.gsub(text, "[(){}%[%]]", "")
	local result = {}
	for token in string.gmatch(text, "[^,;%s]+") do
		local normalized = string.lower(token)
		local number = if normalized == "inf" or normalized == "+inf" or normalized == "infinity" or normalized == "+infinity" then math.huge elseif normalized == "-inf" or normalized == "-infinity" then -math.huge else tonumber(token)
		table.insert(result, number or 0)
	end
	return result
end

local function colorFromValue(value: any): Color3?
	if typeof(value) == "Color3" then
		return value
	elseif typeof(value) == "BrickColor" then
		return value.Color
	end

	local text = tostring(value or "")
	text = string.gsub(text, "[\"']", "")
	text = string.match(text, "^%s*(.-)%s*$") or text

	-- 6-digit hex: #RRGGBB or RRGGBB
	local red, green, blue = string.match(text, "^#?([0-9a-fA-F][0-9a-fA-F])([0-9a-fA-F][0-9a-fA-F])([0-9a-fA-F][0-9a-fA-F])$")
	if red and green and blue then
		return Color3.fromRGB(tonumber(red, 16) or 0, tonumber(green, 16) or 0, tonumber(blue, 16) or 0)
	end

	-- 3-digit hex: #RGB or RGB
	local r1, g1, b1 = string.match(text, "^#?([0-9a-fA-F])([0-9a-fA-F])([0-9a-fA-F])$")
	if r1 and g1 and b1 then
		return Color3.fromRGB(tonumber(r1 .. r1, 16) or 0, tonumber(g1 .. g1, 16) or 0, tonumber(b1 .. b1, 16) or 0)
	end

	local parts = numberParts(value)
	if #parts >= 3 then
		if parts[1] <= 1 and parts[2] <= 1 and parts[3] <= 1 then
			return Color3.new(parts[1], parts[2], parts[3])
		end
		return Color3.fromRGB(parts[1], parts[2], parts[3])
	end

	return nil
end

-- Convert the canonical disk representation back into the Roblox datatype
-- expected by a property. This is deliberately driven by the current property
-- value, not by a hardcoded property-name list.
function Serializer.deserializeValue(current: any, value: any, resolveInstance: ((string) -> Instance?)?, declaredType: string?): any
	if value == nil then return nil end
	local valueType = declaredType or typeof(current)
	-- Only coerce to a color when the property is actually a color. Matching a
	-- "hex-looking" string would turn unrelated string/Content values such as
	-- "abc123" into a Color3.
	if valueType == "Color3" or valueType == "Color3uint8" or typeof(current) == "Color3" then
		return colorFromValue(value) or value
	elseif valueType == "Vector2" then
		local parts = numberParts(value)
		return Vector2.new(parts[1] or 0, parts[2] or 0)
	elseif valueType == "Vector2int16" then
		local parts = numberParts(value)
		return Vector2int16.new(parts[1] or 0, parts[2] or 0)
	elseif valueType == "Vector3" then
		local parts = numberParts(value)
		return Vector3.new(parts[1] or 0, parts[2] or 0, parts[3] or 0)
	elseif valueType == "Vector3int16" then
		local parts = numberParts(value)
		return Vector3int16.new(parts[1] or 0, parts[2] or 0, parts[3] or 0)
	elseif valueType == "UDim" then
		local parts = numberParts(value)
		return UDim.new(parts[1] or 0, parts[2] or 0)
	elseif valueType == "UDim2" then
		local parts = numberParts(value)
		return UDim2.new(parts[1] or 0, parts[2] or 0, parts[3] or 0, parts[4] or 0)
	elseif valueType == "CFrame" or valueType == "OptionalCFrame" then
		if value == "none" or value == "" then
			return if valueType == "OptionalCFrame" then nil else CFrame.new()
		end
		local parts = numberParts(value)
		if #parts >= 12 then
			return CFrame.new(parts[1], parts[2], parts[3], parts[4], parts[5], parts[6], parts[7], parts[8], parts[9], parts[10], parts[11], parts[12])
		end
		return CFrame.new(parts[1] or 0, parts[2] or 0, parts[3] or 0)
	elseif valueType == "NumberRange" then
		local parts = numberParts(value)
		return NumberRange.new(parts[1] or 0, parts[2] or parts[1] or 0)
	elseif valueType == "Rect" then
		local parts = numberParts(value)
		return Rect.new(Vector2.new(parts[1] or 0, parts[2] or 0), Vector2.new(parts[3] or 0, parts[4] or 0))
	elseif valueType == "Ray" then
		local parts = numberParts(value)
		return Ray.new(Vector3.new(parts[1] or 0, parts[2] or 0, parts[3] or 0), Vector3.new(parts[4] or 0, parts[5] or 0, parts[6] or 0))
	elseif valueType == "Region3" or valueType == "Region3int16" then
		local parts = numberParts(value)
		local min = Vector3.new(parts[1] or 0, parts[2] or 0, parts[3] or 0)
		local max = Vector3.new(parts[4] or 0, parts[5] or 0, parts[6] or 0)
		if valueType == "Region3int16" then
			return Region3int16.new(
				Vector3int16.new(min.X, min.Y, min.Z),
				Vector3int16.new(max.X, max.Y, max.Z)
			)
		end
		return Region3.new(min, max)
	elseif valueType == "ContentId" or valueType == "Content" then
		-- A content property accepts a URI string, but converting explicitly
		-- keeps `typeof` stable for code that compares the value.
		local uri = tostring(value)
		local ok, content = pcall(function()
			return Content.fromUri(uri)
		end)
		return if ok and content ~= nil then content else uri
	elseif valueType == "Instance" then
		local reference = tostring(value or "")
		if reference == "" then
			return nil
		end
		return if resolveInstance then resolveInstance(reference) else value
	elseif valueType == "EnumItem" or valueType == "Enum" then
		-- The catalogue publishes enums as `Enum`; older payloads say
		-- `EnumItem`. Either way the current value knows the enum type, which is
		-- the only reliable source of the valid item names.
		if typeof(value) == "EnumItem" then
			return value
		end
		if typeof(current) ~= "EnumItem" then
			return value
		end
		local enumType = current.EnumType
		if type(value) == "number" then
			for _, item in ipairs(enumType:GetEnumItems()) do
				if item.Value == value then
					return item
				end
			end
			return value
		end
		return enumType[tostring(value)] or value
	elseif valueType == "BrickColor" then
		return BrickColor.new(value)
	elseif valueType == "NumberSequence" then
		local points = {}
		for segment in string.gmatch(tostring(value), "[^;]+") do
			local parts = numberParts(segment)
			if #parts >= 2 then
				table.insert(points, NumberSequenceKeypoint.new(parts[1], parts[2], parts[3] or 0))
			end
		end
		return if #points > 0 then NumberSequence.new(points) else value
	elseif valueType == "ColorSequence" then
		local points = {}
		for segment in string.gmatch(tostring(value), "[^;]+") do
			local timeText, colorText = string.match(segment, "^%s*([^%s]+)%s+(.+)%s*$")
			local color = colorFromValue(colorText)
			if timeText and color then
				table.insert(points, ColorSequenceKeypoint.new(tonumber(timeText) or 0, color))
			end
		end
		return if #points > 0 then ColorSequence.new(points) else value
	elseif valueType == "Faces" then
		local text
		if type(value) == "table" then
			local parts = {}
			for _, item in ipairs(value) do table.insert(parts, tostring(item)) end
			text = string.lower(table.concat(parts, ","))
		else
			text = string.lower(tostring(value))
		end
		return Faces.new(
			string.find(text, "top", 1, true) ~= nil,
			string.find(text, "bottom", 1, true) ~= nil,
			string.find(text, "left", 1, true) ~= nil,
			string.find(text, "right", 1, true) ~= nil,
			string.find(text, "front", 1, true) ~= nil,
			string.find(text, "back", 1, true) ~= nil
		)
	elseif valueType == "Axes" then
		local text
		if type(value) == "table" then
			local parts = {}
			for _, item in ipairs(value) do table.insert(parts, tostring(item)) end
			text = string.upper(table.concat(parts, ","))
		else
			text = string.upper(tostring(value))
		end
		local axes = {}
		if string.find(text, "X", 1, true) then table.insert(axes, Enum.Axis.X) end
		if string.find(text, "Y", 1, true) then table.insert(axes, Enum.Axis.Y) end
		if string.find(text, "Z", 1, true) then table.insert(axes, Enum.Axis.Z) end
		return Axes.new(table.unpack(axes))
	elseif valueType == "Font" then
		local family, weight, style = string.match(tostring(value), "^%s*(.-)%s*,%s*(.-)%s*,%s*(.-)%s*$")
		if family then
			local weightEnum = Enum.FontWeight[weight] or Enum.FontWeight.Regular
			local styleEnum = Enum.FontStyle[style] or Enum.FontStyle.Normal
			return Font.new(family, weightEnum, styleEnum)
		end
		return value
	elseif valueType == "PhysicalProperties" then
		local parts = numberParts(value)
		if #parts >= 6 then
			-- AcousticAbsorption is the sixth Studio field. A Studio build whose
			-- constructor predates it must still get the other five.
			local ok, properties = pcall(
				PhysicalProperties.new,
				parts[1], parts[2], parts[3], parts[4], parts[5], parts[6]
			)
			if ok then
				return properties
			end
		end
		if #parts >= 5 then
			return PhysicalProperties.new(parts[1], parts[2], parts[3], parts[4], parts[5])
		end
		return PhysicalProperties.new()
	elseif valueType == "DateTime" then
		if type(value) == "number" then
			return DateTime.fromUnixTimestamp(value)
		end
		local ok, date = pcall(DateTime.fromIsoDate, tostring(value))
		return if ok then date else value
	elseif valueType == "TweenInfo" then
		local parts = string.split(tostring(value), ",")
		for index, part in ipairs(parts) do
			parts[index] = string.match(part, "^%s*(.-)%s*$") or part
		end
		if #parts >= 6 then
			local easingStyle = Enum.EasingStyle[parts[3]] or Enum.EasingStyle.Quad
			local easingDirection = Enum.EasingDirection[parts[4]] or Enum.EasingDirection.Out
			local repeatCount = tonumber(parts[5]) or 0
			local reverses = parts[6] == "true" or parts[6] == "1"
			return TweenInfo.new(
				tonumber(parts[1]) or 1,
				easingStyle,
				easingDirection,
				repeatCount,
				reverses,
				tonumber(parts[2]) or 0
			)
		end
		return value
	else
		return value
	end
end

-- Serialize Roblox values into formats accepted by RobloxTypeParser.
function Serializer.serializeValue(val: any): any
	local valType = typeof(val)

	if valType == "Color3" then
		return string.format("#%02X%02X%02X", math.floor(val.R * 255 + 0.5), math.floor(val.G * 255 + 0.5), math.floor(val.B * 255 + 0.5))
	elseif valType == "Vector3" or valType == "Vector3int16" then
		return string.format("%s, %s, %s", numberString(val.X), numberString(val.Y), numberString(val.Z))
	elseif valType == "Vector2" or valType == "Vector2int16" then
		return string.format("%s, %s", numberString(val.X), numberString(val.Y))
	elseif valType == "UDim2" then
		return string.format("%s, %d, %s, %d", val.X.Scale, val.X.Offset, val.Y.Scale, val.Y.Offset)
	elseif valType == "UDim" then
		return string.format("%s, %d", val.Scale, val.Offset)
	elseif valType == "CFrame" then
		-- Preserve the complete rotation matrix. Euler angles are lossy.
		local components = { val:GetComponents() }
		local formatted = {}
		for _, component in ipairs(components) do
			table.insert(formatted, numberString(component))
		end
		return table.concat(formatted, ", ")
	elseif valType == "NumberRange" then
		return string.format("%s, %s", numberString(val.Min), numberString(val.Max))
	elseif valType == "Rect" then
		return string.format("%s, %s, %s, %s", numberString(val.Min.X), numberString(val.Min.Y), numberString(val.Max.X), numberString(val.Max.Y))
	elseif valType == "Ray" then
		return string.format(
			"%s, %s, %s, %s, %s, %s",
			numberString(val.Origin.X), numberString(val.Origin.Y), numberString(val.Origin.Z),
			numberString(val.Direction.X), numberString(val.Direction.Y), numberString(val.Direction.Z)
		)
	elseif valType == "Region3" then
		local half = val.Size / 2
		local center = val.CFrame.Position
		return string.format(
			"%s, %s, %s, %s, %s, %s",
			numberString(center.X - half.X), numberString(center.Y - half.Y), numberString(center.Z - half.Z),
			numberString(center.X + half.X), numberString(center.Y + half.Y), numberString(center.Z + half.Z)
		)
	elseif valType == "Region3int16" then
		return string.format(
			"%s, %s, %s, %s, %s, %s",
			numberString(val.Min.X), numberString(val.Min.Y), numberString(val.Min.Z),
			numberString(val.Max.X), numberString(val.Max.Y), numberString(val.Max.Z)
		)
	elseif valType == "Instance" then
		return val:GetFullName()
	elseif valType == "EnumItem" then
		return val.Name
	elseif valType == "BrickColor" then
		return val.Name
	elseif valType == "Font" then
		local weight = val.Weight and (val.Weight.Name or tostring(val.Weight)) or "Regular"
		local style = val.Style and (val.Style.Name or tostring(val.Style)) or "Normal"
		return string.format("%s, %s, %s", val.Family, weight, style)
	elseif valType == "Content" or valType == "ContentId" then
		return serializeContent(val)
	elseif valType == "NumberSequence" then
		return serializeSequence(val, false)
	elseif valType == "ColorSequence" then
		return serializeSequence(val, true)
	elseif valType == "PhysicalProperties" then
		local ok, result = pcall(function()
			if val.Density then
				return string.format("%s, %s, %s, %s, %s, %s", val.Density, val.Friction, val.Elasticity, val.FrictionWeight, val.ElasticityWeight, val.AcousticAbsorption or 1)
			end
			return "Default"
		end)
		return if ok then result else "Default"
	elseif valType == "Axes" then
		local names = {}
		for _, name in ipairs({ "X", "Y", "Z" }) do
			local ok, enabled = pcall(function()
				return val[name]
			end)
			if ok and enabled == true then table.insert(names, name) end
		end
		return table.concat(names, ", ")
	elseif valType == "Faces" then
		local names = {}
		for _, name in ipairs({ "Top", "Bottom", "Left", "Right", "Front", "Back" }) do
			if val[name] then table.insert(names, name) end
		end
		return table.concat(names, ", ")
	elseif valType == "table" then
		local result = {}
		for k, v in pairs(val) do
			result[tostring(k)] = Serializer.serializeValue(v)
		end
		return result
	elseif valType == "number" then
		if val ~= val or val == math.huge or val == -math.huge then
			return tostring(val)
		end
		return val
	elseif valType == "string" or valType == "boolean" then
		return val
	elseif valType == "DateTime" then
		return val:ToIsoDate()
	elseif valType == "TweenInfo" then
		local easingStyle = if val.EasingStyle then (val.EasingStyle.Name or tostring(val.EasingStyle)) else "Quad"
		local easingDirection = if val.EasingDirection then (val.EasingDirection.Name or tostring(val.EasingDirection)) else "Out"
		return string.format(
			"%s, %s, %s, %s, %d, %s",
			numberString(val.Time),
			numberString(val.DelayTime),
			easingStyle,
			easingDirection,
			val.RepeatCount,
			tostring(val.Reverses)
		)
	elseif valType == "buffer" then
		return buffer.tostring(val)
	else
		return tostring(val)
	end
end

function Serializer.serializeAttribute(val: any): any
	local valType = typeof(val)
	if valType == "string" or valType == "number" or valType == "boolean" then
		return val
	else
		return {
			type = valType,
			value = Serializer.serializeValue(val),
		}
	end
end

function Serializer.deserializeAttribute(current: any, value: any, resolveInstance: ((string) -> Instance?)?): any
	if type(value) == "table" and value.type ~= nil and value.value ~= nil then
		return Serializer.deserializeValue(current, value.value, resolveInstance, value.type)
	end
	return Serializer.deserializeValue(current, value, resolveInstance)
end

Serializer.ReflectionProperties = {} :: { [string]: { string } }

--[[
	The property names to read for an instance.

	Normally the server's handshake map carries an entry per class with the
	class's own properties plus everything it inherits. A map that has no entry
	for the class (an older server, or a handshake that has not arrived yet) used
	to yield an empty property list, which made the class look like it had no
	properties at all — `Part` captured nothing this way. Falling back to every
	mapped ancestor (`inst:IsA`) still reads the inherited half instead of
	silently returning nothing.
]]
local function propertiesFor(inst: Instance): { string }
	local map = Serializer.ReflectionProperties
	if not map then
		return {}
	end

	local propList = map[inst.ClassName]
	if propList then
		return propList
	end

	local seen = {}
	local union = {}
	for className, properties in pairs(map) do
		if inst:IsA(className) then
			for _, property in ipairs(properties) do
				if not seen[property] then
					seen[property] = true
					table.insert(union, property)
				end
			end
		end
	end
	return union
end

-- Extract all serializable properties from a Roblox Instance dynamically
-- driven by the reflection database sent by the Rovue server.
function Serializer.serializeAllProperties(inst: Instance): { [string]: any }
	local result = {}

	for _, prop in ipairs(propertiesFor(inst)) do
		local canonicalName, val = PropertyRegistry.readCanonical(inst, prop)
		if canonicalName and val ~= nil and Serializer.isRoundTrippable(val) then
			-- One unreadable value must not cost the whole class: a capture
			-- drops a property it cannot serialize, never the instance.
			local ok, serialized = pcall(Serializer.serializeValue, val)
			if ok and serialized ~= nil then
				result[canonicalName] = serialized
			end
		end
	end

	return result
end

return Serializer
