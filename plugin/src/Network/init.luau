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
	verbose: boolean,
	OnMessage: any,
	Connect: (self: any) -> (),
	Disconnect: (self: any) -> (),
	SetVerbose: (self: any, verbose: boolean) -> (),
	IsVerbose: (self: any) -> boolean,
	Log: (self: any, ...any) -> (),
	Warn: (self: any, ...any) -> (),
	Send: (self: any, action: string, data: any) -> (),
}

function Network.new(url: string?): NetworkClient
	local self = setmetatable({}, Network)
	self.url = url or "ws://127.0.0.1:7683"
	self.connected = false
	self.verbose = false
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
	task.spawn(function()
		self:_connectLoop()
	end)
end

function Network:_connectLoop()
	local retryDelay = 3
	while self._isActive do
		if not self.connected and not self._connecting then
			self._connecting = true
			-- Verbosity is granted by each server handshake; never carry it
			-- across a reconnect before the new server has authorized it.
			self.verbose = false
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
								self:Log("[Rovue Plugin] Connected to Rovue server!")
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
						self:Log("[Rovue Plugin] Connected to Rovue server!")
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
						if payload.action == "SYNC_HANDSHAKE" then
							self.verbose = payload.data ~= nil and payload.data.verbose == true
						end
						self.OnMessage:Fire(payload)
					elseif not decodeOk then
						self:Warn("[Rovue Plugin] Failed to decode incoming WebSocket message: " .. tostring(payload))
					end
				end)

				pcall(function()
					self._trove:Connect(client.Closed, function()
						if self.connected then
							self:Warn("[Rovue Plugin] WebSocket Connection Closed.")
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
				self:Log("[Rovue Plugin] Server offline at " .. self.url .. " (Retrying in 3s...)")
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
			local ws = self.webSocket :: any
			if ws then
				ws:Close()
			end
		end)
		self.webSocket = nil
	end
	self:Log("[Rovue Plugin] WebSocket Disconnected.")
end

function Network:SetVerbose(verbose: boolean)
	self.verbose = verbose
end

function Network:IsVerbose(): boolean
	return self.verbose
end

function Network:Log(...: any)
	if self.verbose then
		print(...)
	end
end

function Network:Warn(...: any)
	if self.verbose then
		warn(...)
	end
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

	local ok, err = pcall(function()
		local json = HttpService:JSONEncode(payload)
		local ws = self.webSocket :: any
		if ws then
			ws:Send(json)
		end
	end)
	if not ok then
		warn(string.format("[Rovue Network] Failed to send '%s': %s", tostring(action), tostring(err)))
	end
end

return Network
