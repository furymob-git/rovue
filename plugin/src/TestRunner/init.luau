--!strict
local CollectionService = game:GetService("CollectionService")
local LogService = game:GetService("LogService")
local Serializer = require(script.Parent.Serializer)

local TestRunner = {}

local function valuesEqual(actual: any, expected: any): boolean
	if actual == nil or expected == nil then
		return actual == expected
	end
	if typeof(actual) == "number" and type(expected) == "number" then
		return math.abs(actual - expected) < 0.0001
	end
	if typeof(actual) == "Instance" and type(expected) == "string" then
		local normalized = string.gsub(expected, "\\\\", "/")
		normalized = string.gsub(normalized, "^game/", "")
		local actualPath = string.gsub(actual:GetFullName(), "%.", "/")
		return actualPath == normalized or actual:GetFullName() == expected
	end
	if typeof(actual) == "EnumItem" and type(expected) == "string" then
		local actualText = tostring(actual)
		return actualText == expected or string.sub(actualText, -#expected - 1) == "." .. expected
	end
	if type(expected) == "string" and typeof(actual) ~= "string" then
		return tostring(Serializer.serializeValue(actual)) == expected
	end
	return tostring(actual) == tostring(expected)
end

local function sendResult(networkClient: any, data: any, passed: boolean, message: string)
	networkClient:Send("TEST_RESULT", {
		testId = tostring(data.testId or "unknown"),
		phase = tostring(data.phase or "unknown"),
		passed = passed,
		message = message,
	})
end

local function runStep(networkClient: any, syncClient: any, data: any)
	local path = tostring(data.path or "")
	local phase = tostring(data.phase or "")

	if phase == "VERIFY_SERIALIZER" then
		local value = Serializer.deserializeValue(nil, data.value, syncClient.resolvePath, data.valueType)
		local actual = Serializer.serializeValue(value)
		local expected = data.expected
		sendResult(networkClient, data, valuesEqual(actual, expected), "Serializer produced " .. tostring(actual))
		return
	end

	if phase == "CLEANUP_ORPHANS" then
		local removed = 0
		local rejected = 0
		for _, orphanPath in ipairs(data.paths or {}) do
			local orphan = syncClient.resolvePath(tostring(orphanPath))
			if orphan and string.sub(orphan.Name, 1, #"__rovue_e2e_") == "__rovue_e2e_" then
				local key = syncClient.instanceKey(orphan)
				syncClient.beginIncomingApply(orphan)
				syncClient.unbindInstance(orphan)
				orphan:Destroy()
				syncClient.endIncomingApply(orphan, key)
				removed += 1
			elseif orphan then
				rejected += 1
			end
		end
		local passed = rejected == 0
		sendResult(
			networkClient,
			data,
			passed,
			passed
				and ("Removed " .. tostring(removed) .. " orphaned E2E fixture(s) from Studio")
				or ("Refused to remove " .. tostring(rejected) .. " non-fixture Studio instance(s)")
		)
		return
	end

	local instance = syncClient.resolvePath(path)
	local resolveDeadline = os.clock() + 5
	while not instance and os.clock() < resolveDeadline do
		task.wait(0.05)
		instance = syncClient.resolvePath(path)
	end

	if not instance then
		sendResult(networkClient, data, false, "Instance could not be resolved: " .. path)
		return
	end
	if phase == "VERIFY_OUT_OF_SCOPE" or phase == "MUTATE_OUT_OF_SCOPE" then
		local outsideScope = not syncClient.isInstanceInSyncScope(instance)
		sendResult(networkClient, data, outsideScope, outsideScope and "Instance correctly ignored outside sync scope" or "Instance unexpectedly belongs to sync scope")
		return
	end
	if not syncClient.isInstanceInSyncScope(instance) then
		sendResult(networkClient, data, false, "Instance is outside the configured sync scope: " .. path)
		return
	end

	if phase == "VERIFY_EXISTS" then
		sendResult(networkClient, data, true, "Instance exists at the expected path")
	elseif phase == "VERIFY_SOURCE_CONTAINS" then
		if not instance:IsA("LuaSourceContainer") then
			sendResult(networkClient, data, false, "Instance is not a script")
			return
		end
		local source = tostring((instance :: any).Source or "")
		local expectedFragment = tostring(data.fragment or "")
		local passed = string.find(source, expectedFragment, 1, true) ~= nil
		sendResult(networkClient, data, passed, passed and "Script source contains the expected fragment" or "Script source fragment is missing")
	elseif phase == "VERIFY_PROPERTY" then
		local property = tostring(data.property or "")
		local expected = data.expected
		local instanceValue = instance :: any
		local ok, actual = pcall(function()
			return instanceValue[property]
		end)
		if not ok then
			sendResult(networkClient, data, false, "Could not read property " .. property)
		elseif valuesEqual(actual, expected) then
			sendResult(networkClient, data, true, "Property " .. property .. " has the expected value")
		else
			sendResult(networkClient, data, false, "Expected " .. tostring(expected) .. ", got " .. tostring(actual))
		end
	elseif phase == "WAIT_PROPERTY" then
		local property = tostring(data.property or "")
		local expected = data.expected
		local instanceValue = instance :: any
		local deadline = os.clock() + 5
		while os.clock() < deadline do
			local ok, actual = pcall(function()
				return instanceValue[property]
			end)
			if ok and valuesEqual(actual, expected) then
				sendResult(networkClient, data, true, "Property " .. property .. " converged to the expected value")
				return
			end
			task.wait(0.05)
		end
		local ok, actual = pcall(function()
			return instanceValue[property]
		end)
		if not ok then
			sendResult(networkClient, data, false, "Could not read property " .. property)
		else
			sendResult(networkClient, data, false, "Expected " .. tostring(expected) .. ", got " .. tostring(actual))
		end
	elseif phase == "MUTATE_PROPERTY_DELAYED" then
		local property = tostring(data.property or "")
		local value = data.value
		local instanceValue = instance :: any
		task.wait((tonumber(data.delayMs) or 100) / 1000)
		local ok, errorMessage = pcall(function()
			local current = instanceValue[property]
			local declaredType = data.propertyType
			if not declaredType and (property == "Font" or property == "FontFace") then declaredType = "Font" end
			instanceValue[property] = Serializer.deserializeValue(current, value, syncClient.resolvePath, declaredType)
		end)
		if ok then
			sendResult(networkClient, data, true, "Delayed property change completed in Studio")
		else
			sendResult(networkClient, data, false, "Could not change delayed property: " .. tostring(errorMessage))
		end
	elseif phase == "MUTATE_PROPERTY" or phase == "MUTATE_PROPERTY_REPEAT" then
		local property = tostring(data.property or "")
		local value = data.value
		local instanceValue = instance :: any
		local ok, errorMessage = pcall(function()
			local count = if phase == "MUTATE_PROPERTY_REPEAT" then tonumber(data.count) or 3 else 1
			for _ = 1, count do
				local current = instanceValue[property]
				local declaredType = data.propertyType
				if not declaredType and (property == "Font" or property == "FontFace") then declaredType = "Font" end
				instanceValue[property] = Serializer.deserializeValue(current, value, syncClient.resolvePath, declaredType)
				if count > 1 then task.wait(0.02) end
			end
		end)
		if ok then
			task.wait(0.1)
			sendResult(networkClient, data, true, phase == "MUTATE_PROPERTY_REPEAT" and "Repeated property events emitted in Studio" or "Property " .. property .. " changed in Studio")
		else
			sendResult(networkClient, data, false, "Could not change property " .. property .. ": " .. tostring(errorMessage))
		end
	elseif phase == "MUTATE_RENAME" then
		local newName = tostring(data.newName or "")
		local ok, errorMessage = pcall(function()
			instance.Name = newName
		end)
		if ok then
			task.wait(0.1)
			sendResult(networkClient, data, true, "Instance renamed in Studio")
		else
			sendResult(networkClient, data, false, "Could not rename instance: " .. tostring(errorMessage))
		end
	elseif phase == "MUTATE_DELETE" then
		syncClient.clearReferencesToInstance(instance, false)
		instance:Destroy()
		task.wait(0.1)
		sendResult(networkClient, data, true, "Instance deleted in Studio")
	elseif phase == "MUTATE_MOVE" then
		local parentPath = tostring(data.parentPath or "")
		local targetParent = syncClient.resolvePath(parentPath)
		if not targetParent then
			sendResult(networkClient, data, false, "Move target could not be resolved: " .. parentPath)
			return
		end
		local ok, errorMessage = pcall(function()
			instance.Parent = targetParent
		end)
		if ok then
			task.wait(0.1)
			sendResult(networkClient, data, true, "Instance moved in Studio")
		else
			sendResult(networkClient, data, false, "Could not move instance: " .. tostring(errorMessage))
		end
	elseif phase == "MUTATE_SOURCE_AND_PROPERTY" then
		if not instance:IsA("LuaSourceContainer") then
			sendResult(networkClient, data, false, "Instance is not a script")
			return
		end
		local instanceValue = instance :: any
		local ok, errorMessage = pcall(function()
			local current = instanceValue[tostring(data.property or "")]
			instanceValue[tostring(data.property or "")] = Serializer.deserializeValue(current, data.propertyValue, syncClient.resolvePath)
			instanceValue.Source = tostring(data.sourceValue or "")
		end)
		if ok then
			task.wait(0.1)
			sendResult(networkClient, data, true, "Script source and property changed together in Studio")
		else
			sendResult(networkClient, data, false, "Could not change script source and property: " .. tostring(errorMessage))
		end
	elseif phase == "MUTATE_SOURCE" then
		if not instance:IsA("LuaSourceContainer") then
			sendResult(networkClient, data, false, "Instance is not a script")
			return
		end
		local instanceValue = instance :: any
		local ok, errorMessage = pcall(function()
			instanceValue.Source = tostring(data.value or "")
		end)
		if ok then
			task.wait(0.1)
			sendResult(networkClient, data, true, "Script source changed in Studio")
		else
			sendResult(networkClient, data, false, "Could not change script source: " .. tostring(errorMessage))
		end
	elseif phase == "RECONNECT" then
		sendResult(networkClient, data, true, "Plugin reconnect scheduled")
		task.spawn(function()
			task.wait(0.1)
			networkClient:Disconnect()
			task.wait(0.3)
			networkClient:Connect()
		end)
	elseif phase == "CLEANUP" then
		local key = syncClient.instanceKey(instance)
		syncClient.beginIncomingApply(instance)
		syncClient.unbindInstance(instance)
		instance:Destroy()
		syncClient.endIncomingApply(instance, key)
		sendResult(networkClient, data, true, "Temporary E2E instance removed from Studio")
	elseif phase == "VERIFY_ATTRIBUTE" then
		local attribute = tostring(data.attribute or "")
		local expected = data.expected
		local actual = instance:GetAttribute(attribute)
		if valuesEqual(actual, expected) then
			sendResult(networkClient, data, true, "Attribute " .. attribute .. " has the expected value")
		else
			sendResult(networkClient, data, false, "Expected attribute " .. tostring(expected) .. ", got " .. tostring(actual))
		end
	elseif phase == "REMOVE_ATTRIBUTE" then
		local attribute = tostring(data.attribute or "")
		instance:SetAttribute(attribute, nil)
		task.wait(0.1)
		sendResult(networkClient, data, instance:GetAttribute(attribute) == nil, "Attribute " .. attribute .. " removed in Studio")
	elseif phase == "WAIT_ATTRIBUTE" then
		local attribute = tostring(data.attribute or "")
		local expected = data.expected
		local deadline = os.clock() + 5
		while os.clock() < deadline do
			if valuesEqual(instance:GetAttribute(attribute), expected) then
				sendResult(networkClient, data, true, "Attribute " .. attribute .. " converged to the expected value")
				return
			end
			task.wait(0.05)
		end
		sendResult(networkClient, data, false, "Attribute " .. attribute .. " did not converge")
	elseif phase == "MUTATE_ATTRIBUTE" then
		local attribute = tostring(data.attribute or "")
		local ok, errorMessage = pcall(function()
			instance:SetAttribute(attribute, data.value)
		end)
		if ok then
			task.wait(0.1)
			sendResult(networkClient, data, true, "Attribute " .. attribute .. " changed in Studio")
		else
			sendResult(networkClient, data, false, "Could not change attribute " .. attribute .. ": " .. tostring(errorMessage))
		end
	elseif phase == "VERIFY_TAG" then
		local expectedTag = tostring(data.tag or "")
		local found = false
		for _, tag in ipairs(CollectionService:GetTags(instance)) do
			if tag == expectedTag then
				found = true
				break
			end
		end
		sendResult(networkClient, data, found, found and "Tag is present in Studio" or "Tag is missing in Studio")
	elseif phase == "VERIFY_TAGS" then
		local expectedTags = {}
		for _, tag in ipairs(data.tags or {}) do
			expectedTags[tostring(tag)] = true
		end
		local actualTags = CollectionService:GetTags(instance)
		local actualSet = {}
		for _, tag in ipairs(actualTags) do
			actualSet[tag] = true
		end
		local equal = #actualTags == #(data.tags or {})
		for tag, _ in pairs(expectedTags) do
			if not actualSet[tag] then equal = false end
		end
		sendResult(networkClient, data, equal, equal and "Tags have the expected set" or "Tag set differs from expected")
	elseif phase == "MUTATE_TAGS" then
		local expectedTags = {}
		for _, tag in ipairs(data.tags or {}) do
			expectedTags[tostring(tag)] = true
		end
		for _, tag in ipairs(CollectionService:GetTags(instance)) do
			if not expectedTags[tag] then CollectionService:RemoveTag(instance, tag) end
		end
		for tag, _ in pairs(expectedTags) do
			CollectionService:AddTag(instance, tag)
		end
		task.wait(0.1)
		sendResult(networkClient, data, true, "Tags changed in Studio")
	elseif phase == "WAIT_TAGS" then
		local expectedTags = {}
		for _, tag in ipairs(data.tags or {}) do expectedTags[tostring(tag)] = true end
		local deadline = os.clock() + 5
		while os.clock() < deadline do
			local actualTags = CollectionService:GetTags(instance)
			local actualSet = {}
			for _, tag in ipairs(actualTags) do actualSet[tag] = true end
			local equal = #actualTags == #(data.tags or {})
			for tag, _ in pairs(expectedTags) do if not actualSet[tag] then equal = false end end
			if equal then
				sendResult(networkClient, data, true, "Tags converged to the expected set")
				return
			end
			task.wait(0.05)
		end
		sendResult(networkClient, data, false, "Tags did not converge to the expected set")
	else
		sendResult(networkClient, data, false, "Unknown test phase: " .. phase)
	end
end

function TestRunner.init(networkClient: any, syncClient: any)
	LogService.MessageOut:Connect(function(message: string, messageType: Enum.MessageType)
		local level = "INFO"
		if messageType == Enum.MessageType.MessageWarning then
			level = "WARN"
		elseif messageType == Enum.MessageType.MessageError then
			level = "ERROR"
		end

		networkClient:Send("LOG_MESSAGE", {
			level = level,
			message = message,
		})
	end)

	networkClient.OnMessage:Connect(function(payload: any)
		if payload.action ~= "RUN_TESTS" or payload.source ~= "TEST_RUNNER" then
			return
		end
		task.spawn(function()
			runStep(networkClient, syncClient, payload.data or {})
		end)
	end)
end

return TestRunner
