--!strict
local LogService = game:GetService("LogService")

local TestRunner = {}

function TestRunner.init(networkClient: any)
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
end

return TestRunner
