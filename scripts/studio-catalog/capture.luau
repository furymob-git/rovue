--!nocheck
--[[
	Captures the catalogue Studio's Properties panel actually uses.

	1. In a terminal: node scripts/studio-catalog/sink.js
	2. Open the place in Studio, then paste this file into the command bar.
	3. Wait for "sent N classes" in the output.
	4. In the terminal: node scripts/studio-catalog/build.js
	5. Stop the sink and rebuild Rovue (`cargo build`).

	The rows are not read from the public API dump: the dump disagrees with the
	engine (it deprecates rows Studio still shows, omits engine-only properties,
	and still declares properties the engine no longer reflects). The panel asks
	`ReflectionService` and applies its own rules, which this script mirrors from
	`CompiledPackages/Properties`.
]]

local HttpService = game:GetService("HttpService")
local ReflectionService = game:GetService("ReflectionService")

local URL = "http://127.0.0.1:8799/chunk"
local CLASSES_PER_CHUNK = 25

-- every capability except RobloxEngine, which is what the panel effectively
-- sees; anything above that disappears from the result.
local allCapabilities = {}
for _, capability in ipairs(Enum.SecurityCapability:GetEnumItems()) do
	if capability ~= Enum.SecurityCapability.RobloxEngine then
		table.insert(allCapabilities, capability)
	end
end
local options = { Security = SecurityCapabilities.new(table.unpack(allCapabilities)) }

-- filterOutProperties in CompiledPackages/Properties.
local deny = {
	BaseScript = { Disabled = true },
	Instance = {
		RobloxLocked = true,
		Sandboxed = true,
		SecurityCapabilities = true,
		SourceAssetId = true,
	},
	Script = { Source = true },
	GuiObject = { BackgroundColor = true, BorderColor = true },
	MeshPart = { MeshId = true },
}

local function quote(value)
	return string.format("%q", tostring(value))
end

local function post(payload)
	local response = HttpService:RequestAsync({
		Url = URL,
		Method = "POST",
		Headers = { ["Content-Type"] = "application/json" },
		Body = payload,
	})
	if not response.Success then
		error("sink replied " .. tostring(response.StatusCode) .. ": " .. tostring(response.Body))
	end
end

local function studioVersion()
	local ok, value = pcall(function()
		local environment = (getfenv :: any)()
		local versionFunction = if type(environment) == "table" then environment.version else nil
		if type(versionFunction) == "function" then
			return (versionFunction :: any)()
		end
		return nil
	end)
	return if ok and value ~= nil then tostring(value) else "unknown"
end

post("{\"__meta\":{\"studioVersion\":" .. quote(studioVersion()) .. "}}")

local classList = {}
for _, class in ipairs(ReflectionService:GetClasses()) do
	table.insert(classList, class)
end
table.sort(classList, function(a, b)
	return a.Name < b.Name
end)

-- Instance.new is the only honest creatability test: the dump's tags omit
-- classes the engine accepts and vice versa.
local creatable = {}
for _, class in ipairs(classList) do
	creatable[class.Name] = pcall(function()
		return Instance.new(class.Name)
	end)
end

local batch = {}
local sent = 0

local function flush()
	if #batch == 0 then
		return
	end
	post("{" .. table.concat(batch, ",") .. "}")
	sent += #batch
	batch = {}
end

for _, class in ipairs(classList) do
	local okProperties, properties = pcall(function()
		return ReflectionService:GetPropertiesOfClass(class.Name, options)
	end)
	if okProperties and properties then
		local rows = {}
		for _, property in ipairs(properties) do
			local deniedByClass = deny[property.Owner]
			local denied = deniedByClass ~= nil and deniedByClass[property.Name] == true
			local deprecated = property.Display.DeprecationMessage ~= nil
			local visible = not deprecated and property.Permits.Read ~= nil and not denied
			local writable = property.Permits.Write ~= nil

			-- 1 visible, 2 writable, 4 serialized, 8 deprecated, 16 denied
			local flags = 0
			if visible then flags += 1 end
			if writable then flags += 2 end
			if property.Serialized then flags += 4 end
			if deprecated then flags += 8 end
			if denied then flags += 16 end

			local enumName = property.Type.EnumType
			table.insert(
				rows,
				"["
					.. quote(property.Name)
					.. ","
					.. quote(property.Owner)
					.. ","
					.. quote(property.Display.Category)
					.. ","
					.. quote(property.Type.ScriptType)
					.. ","
					.. quote(property.Type.EngineType)
					.. ","
					.. (enumName and quote(enumName) or "null")
					.. ","
					.. tostring(flags)
					.. "]"
			)
		end

		local category = class.Display and class.Display.Category
		table.insert(
			batch,
			quote(class.Name)
				.. ":{"
				.. "\"superclass\":" .. (class.Superclass and quote(class.Superclass) or "null")
				.. ",\"category\":" .. (category and quote(category) or "null")
				.. ",\"creatable\":" .. tostring(creatable[class.Name] == true)
				.. ",\"rows\":[" .. table.concat(rows, ",") .. "]}"
		)
		if #batch >= CLASSES_PER_CHUNK then
			flush()
		end
	else
		warn("skipping " .. class.Name .. ": " .. tostring(properties))
	end
end
flush()

print(string.format("sent %d classes from Studio %s", sent, studioVersion()))
