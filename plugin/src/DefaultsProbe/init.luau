--!strict
--[[
	DefaultsProbe
	Captures what a brand-new instance of a class actually holds.

	Roblox publishes no machine-readable default for a property: the public API
	dump carries `Default` only on function parameters, ReflectionMetadata.xml and
	the Studio api_docs carry none at all. The only thing that knows that
	`Script.Enabled` is `true`, that `Humanoid.Health` is `100` or that a part's
	`Color` is `#A3A2A5` is a real instance. So we ask one: `Instance.new` in a
	pcall, read through the very same serializer the sync path uses, then destroy
	it. The instance is never parented, so nothing of it ever enters the place.

	The capture is what lets `rovue` be right while Studio is closed: the server
	stores this answer in the project (`defaults.json`) and every later offline run
	reads it instead of guessing.

	A class the engine refuses to create (services, abstract classes) is simply
	absent from the capture. That absence is the honest "unknown": consumers keep
	treating such a default as unknown, which is correct — a service exists on both
	sides and its values belong to the project, not to a fresh instance.
--]]

local Serializer = require(script.Parent.Serializer)

local DefaultsProbe = {}

--[[
	How many classes are probed before yielding. Probing one class reads its entire
	property list, so a large batch would stall a frame; 8 keeps Studio responsive
	while still finishing a few hundred classes quickly.
]]
local CLASSES_PER_CHUNK = 8

--[[
	A class is probed at most once per Studio session, and the answer is replayed
	from here on every later request: re-reading hundreds of instances to produce
	byte-identical values would only burn frames.
]]
DefaultsProbe.Cache = {} :: { [string]: { [string]: any } }
DefaultsProbe.Probed = {} :: { [string]: boolean }
-- Why a class could not be captured, so the log names the reason instead of
-- only counting the classes.
DefaultsProbe.Failures = {} :: { [string]: string }

--[[
	Two overlapping runs would stream interleaved chunks that the server cannot
	assemble into one coherent capture, so a second request is refused.
]]
DefaultsProbe.Busy = false

local function note(log: ((string, string) -> ())?, level: string, message: string)
	if log then
		log(level, message)
	elseif level == "warning" or level == "error" then
		warn("[Rovue DefaultsProbe] " .. message)
	else
		print("[Rovue DefaultsProbe] " .. message)
	end
end

--[[
	Which engine build wrote the capture. A default belongs to an engine version,
	so the file records where it came from. `version` is a global of the Roblox
	environment; it is looked up dynamically and defensively, because a probe that
	cannot name its engine must still return its values rather than fail.
]]
function DefaultsProbe.engineVersion(): string
	local ok, value = pcall(function()
		local environment = (getfenv :: any)()
		local versionFunction = if type(environment) == "table" then environment.version else nil
		if type(versionFunction) == "function" then
			return (versionFunction :: any)()
		end
		return nil
	end)

	if ok and (type(value) == "string" or type(value) == "number") and tostring(value) ~= "" then
		return tostring(value)
	end
	return "unknown"
end

--[[
	One class: create, read, destroy. Anything that throws on the way — an
	uncreatable class, a property the engine refuses to read — leaves that class (or
	property) out of the result instead of being papered over with a guess.
]]
function DefaultsProbe.probe(className: string): { [string]: any }?
	if DefaultsProbe.Probed[className] then
		return DefaultsProbe.Cache[className]
	end
	DefaultsProbe.Probed[className] = true

	local created, instance = pcall(function()
		return Instance.new(className)
	end)
	if not created or instance == nil then
		DefaultsProbe.Failures[className] = "Instance.new: " .. tostring(instance)
		DefaultsProbe.Probed[className] = nil
		return nil
	end

	local read, captured = pcall(function()
		return Serializer.serializeAllProperties(instance)
	end)

	-- Destroyed even when the read failed: a probe must never leave an instance
	-- behind, not even an unparented one.
	pcall(function()
		(instance :: any):Destroy()
	end)

	if read and captured and next(captured) ~= nil then
		DefaultsProbe.Cache[className] = captured
		DefaultsProbe.Failures[className] = nil
		return captured
	end

	DefaultsProbe.Failures[className] = if not read
		then "read failed: " .. tostring(captured)
		else "no serializable property"

	-- Do not remember this attempt as the final answer. A probe that ran before
	-- the handshake delivered the reflection map (or before a class appeared in
	-- it) captured nothing through no fault of the class, and the session cache
	-- then made that emptiness permanent: `Part` stayed unknown for the whole
	-- Studio session. The next request asks again.
	DefaultsProbe.Probed[className] = nil
	return nil
end

--[[
	The serialized defaults of one class, probed from the engine and cached for
	the session.

	This is the only default a value may be compared against. Roblox publishes
	none (its API dump carries `Default` on function parameters only, and
	ReflectionMetadata.xml carries none at all), and the reflection table the
	server sends is third-party data, so letting a stale table decide that a real
	value is "just the default" would drop it silently. A value read from the
	engine through the same serializer the sync uses compares exactly.

	`nil` means the engine could not be asked (services and abstract classes
	refuse `Instance.new`): callers must keep what they have rather than treat it
	as "nothing is a default".
]]
function DefaultsProbe.defaults(className: string): { [string]: any }?
	return DefaultsProbe.probe(className)
end

--[[
	Answers a `DEFAULTS_REQUEST` with chunked `DEFAULTS_CAPTURE` messages.

	`classes` is what the server wants (the classes the reflection database calls
	creatable); when it is missing the plugin falls back to the classes the
	handshake already described, so an older server still gets a capture. Every
	chunk index from 1 to `totalChunks` is sent, even an empty one, because that is
	how the server tells "finished" from "still streaming".

	This is not a one-shot handshake reply: the server re-sends the request
	mid-session when the capture stored in the project belongs to a different
	Studio build than the one that just connected (`reason == "version-mismatch"`).
	Every run re-reads `DefaultsProbe.engineVersion()` and stamps each chunk with
	it, so the replacement capture always names the engine that is connected now.
	Probing a class a second time is served from the session cache — the values
	belong to this engine for the whole session — and a completed run may be
	re-run any number of times. The send is idempotent on the server, which
	replaces the stored capture with the fresh chunks.
]]
function DefaultsProbe.run(
	classes: { string }?,
	networkClient: any,
	log: ((string, string) -> ())?,
	reason: string?
): ()
	if DefaultsProbe.Busy then
		note(log, "info", "A defaults capture is already running; ignoring the duplicate request")
		return
	end

	local targets: { string } = {}
	if classes ~= nil and #classes > 0 then
		for _, className in ipairs(classes) do
			table.insert(targets, className)
		end
	else
		for className in pairs(Serializer.ReflectionProperties) do
			table.insert(targets, className)
		end
	end
	table.sort(targets)

	if #targets == 0 then
		note(log, "warning", "Nothing to capture: the server asked for no class and no reflection map is loaded yet")
		return
	end

	DefaultsProbe.Busy = true
	local engineVersion = DefaultsProbe.engineVersion()
	local totalChunks = math.max(1, math.ceil(#targets / CLASSES_PER_CHUNK))
	local why = if reason == "version-mismatch"
		then " (the project's capture is from a different Studio build)"
		else ""
	note(log, "info", string.format("Capturing default values for %d class(es)%s...", #targets, why))

	local capturedClasses = 0
	local capturedProperties = 0
	local unprobedClasses = 0
	local unprobedNames: { string } = {}

	local finished, failure = pcall(function()
		for index = 1, totalChunks do
			local chunk: { [string]: any } = {}
			local first = (index - 1) * CLASSES_PER_CHUNK + 1
			local last = math.min(index * CLASSES_PER_CHUNK, #targets)

			for position = first, last do
				local className = targets[position]
				local captured = DefaultsProbe.probe(className)
				if captured ~= nil then
					chunk[className] = captured
					capturedClasses += 1
					for _ in pairs(captured) do
						capturedProperties += 1
					end
				else
					unprobedClasses += 1
					if #unprobedNames < 12 then
						table.insert(
							unprobedNames,
							className .. " (" .. (DefaultsProbe.Failures[className] or "no capture") .. ")"
						)
					end
				end
			end

			networkClient:Send("DEFAULTS_CAPTURE", {
				engineVersion = engineVersion,
				chunkIndex = index,
				totalChunks = totalChunks,
				classes = chunk,
			})

			-- Yield between chunks so a capture never blocks Studio's frame.
			task.wait()
		end
	end)

	-- Cleared on every path, not just the happy one: a stuck flag would silently
	-- refuse every later capture in this session.
	DefaultsProbe.Busy = false

	if not finished then
		note(
			log,
			"warning",
			string.format("Defaults capture stopped after %d class(es): %s", capturedClasses, tostring(failure))
		)
		return
	end

	note(
		log,
		"info",
		string.format(
			"Captured %d default(s) on %d class(es) for the offline schema",
			capturedProperties,
			capturedClasses
		)
	)
	if unprobedClasses > 0 then
		note(
			log,
			"warning",
			string.format(
				"%d class(es) could not be captured, so their defaults stay unknown: %s",
				unprobedClasses,
				table.concat(unprobedNames, ", ")
					.. (if unprobedClasses > #unprobedNames then "…" else "")
			)
		)
	end
end

return DefaultsProbe
