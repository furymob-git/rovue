--!strict
local HttpService = game:GetService("HttpService")

local Network = {}
Network.__index = Network

export type NetworkClient = {
	url: string,
	connected: boolean,
	OnMessage: BindableEvent,
	Connect: (self: any) -> (),
	Disconnect: (self: any) -> (),
	Send: (self: any, action: string, data: any) -> (),
}

function Network.new(url: string): NetworkClient
	local self = setmetatable({}, Network)
	self.url = url
	self.connected = false
	self.OnMessage = Instance.new("BindableEvent")
	self._isPolling = false
	return (self :: any) :: NetworkClient
end

function Network:Connect()
	if self.connected then
		return
	end
	self.connected = true
	self._isPolling = true

	task.spawn(function()
		local retryDelay = 1
		while self._isPolling do
			local success, result = pcall(function()
				return HttpService:GetAsync(self.url .. "/handshake")
			end)

			if success then
				retryDelay = 1
				local ok, data = pcall(function()
					return HttpService:JSONDecode(result)
				end)
				if ok and data then
					self.OnMessage:Fire(data)
				end
			else
				retryDelay = math.min(retryDelay * 2, 10)
			end
			task.wait(retryDelay)
		end
	end)
end

function Network:Disconnect()
	self.connected = false
	self._isPolling = false
end

function Network:Send(action: string, data: any)
	if not self.connected then
		return
	end

	local payload = {
		transactionId = HttpService:GenerateGUID(false),
		source = "STUDIO",
		action = action,
		data = data,
	}

	task.spawn(function()
		pcall(function()
			HttpService:PostAsync(
				self.url .. "/sync",
				HttpService:JSONEncode(payload),
				Enum.HttpContentType.ApplicationJson
			)
		end)
	end)
end

return Network
