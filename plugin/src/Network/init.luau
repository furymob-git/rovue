--!strict
--[[
	Network
	Full WebSocket Native Client for Rovue Studio Plugin using Packages.Signal and Trove
--]]

local HttpService = game:GetService("HttpService")
local Packages = script.Parent.Packages
local Signal = require(Packages.Signal)
local Trove = require(Packages.Trove)

local Network = {}
Network.__index = Network
Network.PROTOCOL_VERSION = 1

export type NetworkClient = {
	url: string,
	connected: boolean,
	OnMessage: any,
	Connect: (self: any) -> (),
	Disconnect: (self: any) -> (),
	Send: (self: any, action: string, data: any) -> (),
}

function Network.new(url: string?): NetworkClient
	local self = setmetatable({}, Network)
	self.url = url or "ws://127.0.0.1:7683"
	self.connected = false
	self._connecting = false
	self.OnMessage = Signal()
	self.webSocket = nil
	self._isActive = false
	self._trove = Trove.new()
	return (self :: any) :: NetworkClient
end

function Network:Connect()
	if self._isActive then
		return
	end
	self._isActive = true
	print(string.format("[Rovue Plugin] 🔌 Connecting WebSocket to %s...", self.url))

	task.spawn(function()
		self:_connectLoop()
	end)
end

function Network:_connectLoop()
	local retryDelay = 3
	while self._isActive do
		if not self.connected and not self._connecting then
			self._connecting = true
			self._trove:Clean()

			local success, client = pcall(function()
				return (HttpService :: any):CreateWebStreamClient(Enum.WebStreamClientType.WebSocket, {
					Url = self.url,
				})
			end)

			if success and client then
				self.webSocket = client

				pcall(function()
					if (client :: any).Opened then
						self._trove:Connect((client :: any).Opened, function()
							if not self.connected then
								self.connected = true
								self._connecting = false
								print("[Rovue Plugin] ✅ Connected to Rovue server!")
								self:Send("CLIENT_HELLO", {
									placeId = game.PlaceId,
									jobId = game.JobId,
								})
							end
						end)
					end
				end)

				self._trove:Connect(client.MessageReceived, function(rawMsg)
					if not self.connected then
						self.connected = true
						self._connecting = false
						print("[Rovue Plugin] ✅ Connected to Rovue server!")
					end

					local msgStr = ""
					if type(rawMsg) == "string" then
						msgStr = rawMsg
					elseif type(rawMsg) == "table" then
						msgStr = rawMsg.Data or rawMsg.Text or rawMsg.Message or ""
					else
						msgStr = tostring(rawMsg)
					end

					local decodeOk, payload = pcall(function()
						return HttpService:JSONDecode(msgStr)
					end)

					if decodeOk and payload then
						self.OnMessage:Fire(payload)
					end
				end)

				pcall(function()
					self._trove:Connect(client.Closed, function()
						if self.connected then
							warn("[Rovue Plugin] ⚠️ WebSocket Connection Closed.")
						end
						self.connected = false
						self._connecting = false
						self.webSocket = nil
					end)
				end)

				task.spawn(function()
					task.wait(0.2)
					if self.webSocket == client and not self.connected then
						self:Send("CLIENT_HELLO", {
							placeId = game.PlaceId,
							jobId = game.JobId,
						})
					end
				end)
			else
				self._connecting = false
				print("[Rovue Plugin] 🔌 Server offline at " .. self.url .. " (Retrying in 3s...)")
			end
		end
		task.wait(retryDelay)
	end
end

function Network:Disconnect()
	self._isActive = false
	self.connected = false
	self._connecting = false
	self._trove:Clean()
	if self.webSocket then
		pcall(function()
			(self.webSocket :: any):Close()
		end)
		self.webSocket = nil
	end
	print("[Rovue Plugin] 🛑 WebSocket Disconnected.")
end

function Network:Send(action: string, data: any)
	if not self.webSocket then
		return
	end

	local payload = {
		protocolVersion = Network.PROTOCOL_VERSION,
		transactionId = HttpService:GenerateGUID(false),
		source = "STUDIO",
		action = action,
		data = data or {},
	}

	pcall(function()
		(self.webSocket :: any):Send(HttpService:JSONEncode(payload))
	end)
end

return Network
