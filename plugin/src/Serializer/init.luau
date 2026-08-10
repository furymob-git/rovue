--!strict
--[[
	Serializer
	Future-proof Luau Roblox Data Type & Instance Serializer for Rovue
--]]

local CollectionService = game:GetService("CollectionService")

local Serializer = {}

-- Serialize any Roblox Data Type to clean, JSON/YAML compatible format
function Serializer.serializeValue(val: any): any
	local valType = typeof(val)

	if valType == "Color3" then
		return string.format("#%02X%02X%02X", math.floor(val.R * 255 + 0.5), math.floor(val.G * 255 + 0.5), math.floor(val.B * 255 + 0.5))
	elseif valType == "Vector3" then
		return string.format("%g, %g, %g", val.X, val.Y, val.Z)
	elseif valType == "Vector2" then
		return string.format("%g, %g", val.X, val.Y)
	elseif valType == "UDim2" then
		return string.format("{%g, %d}, {%g, %d}", val.X.Scale, val.X.Offset, val.Y.Scale, val.Y.Offset)
	elseif valType == "UDim" then
		return string.format("{%g, %d}", val.Scale, val.Offset)
	elseif valType == "CFrame" then
		local pos = val.Position
		local rx, ry, rz = val:ToOrientation()
		return string.format("%g, %g, %g, %g, %g, %g", pos.X, pos.Y, pos.Z, math.deg(rx), math.deg(ry), math.deg(rz))
	elseif valType == "NumberRange" then
		return string.format("%g, %g", val.Min, val.Max)
	elseif valType == "Rect" then
		return string.format("%g, %g, %g, %g", val.Min.X, val.Min.Y, val.Max.X, val.Max.Y)
	elseif valType == "EnumItem" then
		return val.Name
	elseif valType == "Font" then
		return val.Family
	elseif valType == "table" then
		local result = {}
		for k, v in pairs(val) do
			result[tostring(k)] = Serializer.serializeValue(v)
		end
		return result
	else
		return val
	end
end

-- Extract properties, attributes, and tags from a Roblox Instance
function Serializer.serializeInstance(inst: Instance, changedProperties: { [string]: any }?): { [string]: any }
	local result = {
		name = inst.Name,
		className = inst.ClassName,
		properties = {},
		attributes = {},
		tags = CollectionService:GetTags(inst)
	}

	-- Serialize attributes
	local rawAttrs = inst:GetAttributes()
	for k, v in pairs(rawAttrs) do
		result.attributes[k] = Serializer.serializeValue(v)
	end

	-- Serialize provided changed properties
	if changedProperties then
		for propName, propValue in pairs(changedProperties) do
			if propName ~= "Parent" and propName ~= "Name" and propName ~= "ClassName" then
				result.properties[propName] = Serializer.serializeValue(propValue)
			end
		end
	end

	return result
end

return Serializer
