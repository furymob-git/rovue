--!strict
--[[
	Network
	WebSocket client for the Rovue server, built on the Studio WebStream API.

	The URL is not baked in: `SetUrl` retargets an idle or live client, which is
	what the settings panel drives. Connection state is observable through
	`OnStateChanged` so the UI can stay truthful without polling.
--]]

local HttpService = game:GetService("HttpService")
local Packages = script.Parent.Packages
local Signal = require(Packages.Signal)
local Trove = require(Packages.Trove)

local Network = {}
Network.__index = Network

Network.PROTOCOL_VERSION = 1
Network.DEFAULT_URL = "ws://127.0.0.1:7683"

local RETRY_DELAY_SECONDS = 3
local HELLO_FALLBACK_SECONDS = 0.5

export type NetworkClient = {
	url: string,
	connected: boolean,
	state: string,
	verbose: boolean,
	OnMessage: any,
	OnStateChanged: any,
	Connect: (self: any) -> (),
	Disconnect: (self: any) -> (),
	Reconnect: (self: any) -> (),
	SetUrl: (self: any, url: string) -> (),
	IsConnected: (self: any) -> boolean,
	SetVerbose: (self: any, verbose: boolean) -> (),
	IsVerbose: (self: any) -> boolean,
	Log: (self: any, ...any) -> (),
	Warn: (self: any, ...any) -> (),
	Send: (self: any, action: string, data: any) -> (),
}

function Network.new(url: string?): NetworkClient
	local self = setmetatable({}, Network)
	self.url = url or Network.DEFAULT_URL
	self.connected = false
	self.state = "idle"
	self.verbose = false
	self._connecting = false
	self._isActive = false
	self._reconnectImmediately = false
	self._helloSent = false
	self.OnMessage = Signal()
	self.OnStateChanged = Signal()
	self.webSocket = nil
	self._trove = Trove.new()
	return (self :: any) :: NetworkClient
end

local function setState(self: any, state: string)
	if self.state == state then
		return
	end
	self.state = state
	self.connected = state == "connected"
	self.OnStateChanged:Fire(state, self.url)
end

local function sendHello(self: any)
	if self._helloSent or not self.webSocket then
		return
	end
	self._helloSent = true
	self:Send("CLIENT_HELLO", {
		placeId = game.PlaceId,
		jobId = game.JobId,
	})
end

local function closeSocket(self: any)
	local socket = self.webSocket
	self.webSocket = nil
	self._helloSent = false
	if socket then
		pcall(function()
			socket:Close()
		end)
	end
end

function Network:Connect()
	if self._isActive then
		return
	end
	self._isActive = true
	self:Log("[Rovue Plugin] Connecting to " .. self.url .. " ...")
	task.spawn(function()
		self:_connectLoop()
	end)
end

--[[
	Drops the current socket and retries right away instead of waiting for the
	next retry tick. Used by the settings panel after the address changes.
]]
function Network:Reconnect()
	if not self._isActive then
		return
	end
	self._reconnectImmediately = true
	self._connecting = false
	setState(self, "disconnected")
	closeSocket(self)
	self._trove:Clean()
end

function Network:SetUrl(url: string)
	if url == "" or url == self.url then
		return
	end
	self.url = url
	if self._isActive then
		self:Log("[Rovue Plugin] Server address changed, reconnecting to " .. url)
		self:Reconnect()
	end
end

function Network:IsConnected(): boolean
	return self.connected
end

function Network:_connectLoop()
	while self._isActive do
		if not self.connected and not self._connecting then
			self._connecting = true
			self._reconnectImmediately = false
			-- Verbosity is granted by each server handshake; never carry it
			-- across a reconnect before the new server has authorized it.
			self.verbose = false
			self._trove:Clean()
			closeSocket(self)
			setState(self, "connecting")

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
								self._connecting = false
								setState(self, "connected")
								self:Log("[Rovue Plugin] Connected to Rovue server!")
								sendHello(self)
							end
						end)
					end
				end)

				self._trove:Connect(client.MessageReceived, function(rawMsg)
					if not self.connected then
						self._helloSent = false
						self._connecting = false
						setState(self, "connected")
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
						self._connecting = false
						self.webSocket = nil
						self._helloSent = false
						setState(self, "disconnected")
					end)
				end)

				-- Some Studio builds do not fire `Opened` reliably; make sure the
				-- server still learns who we are.
				task.delay(HELLO_FALLBACK_SECONDS, function()
					if self._isActive and self.webSocket == client and not self._helloSent then
						sendHello(self)
					end
				end)
			else
				self._connecting = false
				setState(self, "disconnected")
				self:Log("[Rovue Plugin] Server offline at " .. self.url .. " (Retrying...)")
			end
		end

		local delay = if self._reconnectImmediately then 0.05 else RETRY_DELAY_SECONDS
		task.wait(delay)
	end
end

function Network:Disconnect()
	self._isActive = false
	self._connecting = false
	self._helloSent = false
	closeSocket(self)
	self._trove:Clean()
	setState(self, "idle")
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
