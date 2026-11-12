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
local DefaultsProbe = require(script.Parent.DefaultsProbe)

local Network = {}
Network.__index = Network

Network.PROTOCOL_VERSION = 1
-- Sent in CLIENT_HELLO: the server lets only the newest plugin sync, so a
-- Creator Store copy and a local build cannot both write to the same place.
Network.PLUGIN_VERSION = "0.1.7"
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
	self._verboseRequested = false
	self._verboseGranted = false
	self._connecting = false
	self._isActive = false
	self._connectLoopThread = nil
	self._loopGeneration = 0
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
	-- The raw Studio build (`version()`), e.g. "0.741.19.7411056"; the server uses
	-- it to judge whether the project's default capture belongs to this engine.
	-- `DefaultsProbe.engineVersion()` falls back to "unknown" on its own, so a
	-- Studio that cannot name itself still says who it is.
	self:Send("CLIENT_HELLO", {
		placeId = game.PlaceId,
		jobId = game.JobId,
		engineVersion = DefaultsProbe.engineVersion(),
		pluginVersion = Network.PLUGIN_VERSION,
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

--[[
	Invariant: at most ONE `_connectLoop` is live at a time.

	`Connect` is idempotent while active, and when the previous loop is merely
	parked on its retry wait it is reused instead of started again. That loop
	re-reads `_isActive` at the top of every iteration, so raising the flag is
	enough to make it resume. A fresh loop is spawned only when the previous one
	is dead, and it is tagged with a new generation so a stale loop can never act
	alongside its successor. Together with an idempotent `Disconnect`, a
	stop/start cycle can no longer leak a permanent loop or race two loops onto
	the same socket.
]]
function Network:Connect()
	if self._isActive then
		return
	end
	self._isActive = true

	local existing = self._connectLoopThread
	if existing and coroutine.status(existing) ~= "dead" then
		-- Reuse the parked loop: it is about to observe `_isActive == true` and
		-- continue. Spawning here as well would break the single-loop invariant.
		return
	end

	self:Log("[Rovue Plugin] Connecting to " .. self.url .. " ...")
	local generation = (self._loopGeneration :: number) + 1
	self._loopGeneration = generation
	self._connectLoopThread = task.spawn(function()
		self:_connectLoop(generation)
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

function Network:_connectLoop(generation: number)
	while self._isActive and self._loopGeneration == generation do
		if not self.connected and not self._connecting then
			self._connecting = true
			self._reconnectImmediately = false
			-- Server-granted verbosity is per connection: never carry it across a
			-- reconnect before the new server has authorized it. What the user
			-- asked for with the panel's toggle does survive, because it is a
			-- setting, not a grant.
			self._verboseGranted = false
			self:_applyVerbosity()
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
							self._verboseGranted = payload.data ~= nil and payload.data.verbose == true
							self:_applyVerbosity()
						end
						self.OnMessage:Fire(payload)
					elseif not decodeOk then
						self:Warn("[Rovue Plugin] Failed to decode incoming WebSocket message: " .. tostring(payload))
					end
				end)

				pcall(function()
					self._trove:Connect(client.Closed, function()
						-- Informational: a connection can close because the user asked for
						-- it. An unexpected drop is reported as a warning by the session's
						-- own "Server unreachable, retrying…" message.
						if self.connected then
							self:Log("[Rovue Plugin] WebSocket Connection Closed.")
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
	-- Idempotent: a second call after the first has already parked the loop and
	-- torn the socket down must not repeat the teardown or the log line. The
	-- loop itself is not cancelled; it exits on its own at the next iteration
	-- when it sees `_isActive == false`.
	if not self._isActive and self.webSocket == nil and self.state == "idle" then
		return
	end
	self._isActive = false
	self._connecting = false
	self._helloSent = false
	closeSocket(self)
	self._trove:Clean()
	setState(self, "idle")
	self:Log("[Rovue Plugin] WebSocket Disconnected.")
end

--[[
	Effective verbosity = what the user asked for, or what the server granted.
	Either side can turn the log on; only the server grant is dropped when the
	connection is rebuilt.
]]
function Network:_applyVerbosity()
	self.verbose = self._verboseRequested == true or self._verboseGranted == true
end

function Network:SetVerbose(verbose: boolean)
	self._verboseRequested = verbose == true
	self:_applyVerbosity()
end

function Network:IsVerbose(): boolean
	return self.verbose
end

--[[
	Informational output, opt-in: a normal session prints nothing.
]]
function Network:Log(...: any)
	if self.verbose then
		print(...)
	end
end

--[[
	Warnings and errors are always reported, verbose or not: they are the reason
	the log exists.
]]
function Network:Warn(...: any)
	warn(...)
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
