--!strict
--[[
	Settings
	The plugin's persisted preferences: where the Rovue server lives and how the
	plugin should behave. Values are stored through `plugin:SetSetting`, so they
	survive Studio restarts and are shared by every Rovue window (sync panel,
	diff modal, toolbar actions).
--]]

local Settings = {}

local KEYS = {
	host = "Rovue.Host",
	port = "Rovue.Port",
	autoConnect = "Rovue.AutoConnect",
	verbose = "Rovue.Verbose",
}

Settings.DEFAULTS = {
	host = "127.0.0.1",
	port = 7683,
	autoConnect = false,
	verbose = false,
}

Settings.PORT_RANGE = { min = 1, max = 65535 }

--[[
	Accepts everything a user may reasonably paste: "127.0.0.1", "localhost",
	"ws://192.168.1.20:8080", "ws://host", "host:9000".
	Returns `host, port` (port is nil when the text does not carry one).
]]
function Settings.parseAddress(text: string): (string, number?)
	local value = string.gsub(text or "", "%s", "")
	value = string.gsub(value, "^wss?://", "")
	value = string.gsub(value, "/.*$", "")
	if value == "" then
		return "", nil
	end

	local host, portText = string.match(value, "^(.+):(%d+)$")
	if host and portText then
		return host, tonumber(portText)
	end
	return value, nil
end

function Settings.isValidHost(host: string): boolean
	return host ~= nil and host ~= "" and string.find(host, "^[%w%.%-_]+$") ~= nil
end

function Settings.isValidPort(port: number?): boolean
	if type(port) ~= "number" or port ~= port then
		return false
	end
	return port >= Settings.PORT_RANGE.min and port <= Settings.PORT_RANGE.max and port == math.floor(port)
end

--[[
	Builds the WebSocket URL the Network client connects to.
]]
function Settings.serverUrl(state: any): string
	local host = if Settings.isValidHost(state.host) then state.host else Settings.DEFAULTS.host
	local port = if Settings.isValidPort(state.port) then state.port else Settings.DEFAULTS.port
	return string.format("ws://%s:%d", host, port)
end

--[[
	Reads the stored settings, falling back to defaults for anything missing or
	out of range.
]]
function Settings.load(plugin: Plugin): any
	local function read(key: string, fallback: any)
		local ok, value = pcall(function()
			return plugin:GetSetting(key)
		end)
		if ok and value ~= nil then
			return value
		end
		return fallback
	end

	local host = read(KEYS.host, Settings.DEFAULTS.host)
	if type(host) ~= "string" or not Settings.isValidHost(host) then
		host = Settings.DEFAULTS.host
	end

	local port = read(KEYS.port, Settings.DEFAULTS.port)
	if not Settings.isValidPort(port) then
		port = Settings.DEFAULTS.port
	end

	return {
		host = host,
		port = port,
		autoConnect = read(KEYS.autoConnect, Settings.DEFAULTS.autoConnect) == true,
		verbose = read(KEYS.verbose, Settings.DEFAULTS.verbose) == true,
	}
end

--[[
	Persists the settings. Returns the normalized state that was written.
]]
function Settings.save(plugin: Plugin, state: any): any
	local normalized = {
		host = if Settings.isValidHost(state.host) then state.host else Settings.DEFAULTS.host,
		port = if Settings.isValidPort(state.port) then state.port else Settings.DEFAULTS.port,
		autoConnect = state.autoConnect == true,
		verbose = state.verbose == true,
	}

	pcall(function()
		plugin:SetSetting(KEYS.host, normalized.host)
		plugin:SetSetting(KEYS.port, normalized.port)
		plugin:SetSetting(KEYS.autoConnect, normalized.autoConnect)
		plugin:SetSetting(KEYS.verbose, normalized.verbose)
	end)

	return normalized
end

function Settings.reset(plugin: Plugin): any
	return Settings.save(plugin, {
		host = Settings.DEFAULTS.host,
		port = Settings.DEFAULTS.port,
		autoConnect = Settings.DEFAULTS.autoConnect,
		verbose = Settings.DEFAULTS.verbose,
	})
end

return Settings
