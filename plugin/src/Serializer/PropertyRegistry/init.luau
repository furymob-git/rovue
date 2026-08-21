--!strict
--[[
	PropertyRegistry
	Centralized, declarative registry for Roblox instance property canonicalization,
	aliasing, derived property suppression, and echo prevention.
--]]

local PropertyRegistry = {}

local IGNORED_PROPERTIES: { [string]: boolean } = {
	Parent = true,
	Name = true,
	ClassName = true,
	UniqueId = true,
	Sandboxed = true,
	PredictionMode = true,
	Capabilities = true,
	IsInSandbox = true,
	AttributesReplicate = true,
	AttributesSerialize = true,
}

type TransformFn = (inst: Instance, propName: string) -> (string?, any)

local PROPERTY_TRANSFORMS: { [string]: TransformFn } = {
	Disabled = function(inst: Instance, _propName: string)
		if inst:IsA("LuaSourceContainer") then
			local ok, disabled = pcall(function()
				return (inst :: any).Disabled
			end)
			if ok and disabled ~= nil then
				return "Enabled", not disabled
			end
		end
		return nil, nil
	end,
}

--- Check if a property is allowed to be tracked and synced for an instance.
function PropertyRegistry.shouldTrack(_inst: Instance, propName: string): boolean
	if IGNORED_PROPERTIES[propName] then
		return false
	end

	return true
end

--- Read the canonical property name and raw/transformed value from an instance.
--- Returns (canonicalName, value) or (nil, nil) if the property is ignored.
function PropertyRegistry.readCanonical(inst: Instance, propName: string): (string?, any)
	if not PropertyRegistry.shouldTrack(inst, propName) then
		return nil, nil
	end

	local transform = PROPERTY_TRANSFORMS[propName]
	if transform then
		return transform(inst, propName)
	end

	local ok, val = pcall(function()
		return (inst :: any)[propName]
	end)

	if ok and val ~= nil then
		return propName, val
	end

	return nil, nil
end

return PropertyRegistry
