--!strict
--[[
	Main
	Rovue Studio plugin entry point.

	Owns the toolbar, the persisted settings and the sync session: it wires the
	network client, the sync engine, the dockable panel and the reconciliation
	window together, and tears everything down on unload.
--]]

local plugin = script:FindFirstAncestorWhichIsA("Plugin") or (plugin :: any)
if not plugin then
	return
end

--[[
	Never start during a playtest.

	Studio's "Load user plugins in test mode" setting loads a fresh copy of every
	user plugin inside the running playtest. That copy would create its own
	toolbar button, dock widget and network client while the place is running,
	where Rovue has nothing to sync. Returning here keeps the test-mode copy
	completely inert: no toolbar icon, no panel, no socket.

	The check runs before the single-instance claim and before any module is
	required, so even the registry is left untouched.

	`IsEdit` is the catch-all: it is false while a playtest runs, and also
	while one is paused (where `IsRunning` is false too). Edit mode is the only
	context where Rovue is allowed to start.
]]
local RunService = game:GetService("RunService")
if RunService:IsRunning() or RunService:IsRunMode() or not RunService:IsEdit() then
	return
end

--[[
	Single-instance guard.

	A Creator Store copy and a local build of Rovue are two separate plugins in
	the same Studio session. Both would create their own toolbar button, panel and
	network client, and both would write to the place. `shared` (the `_G` table)
	is shared across plugins, and this check-and-claim never yields, so exactly
	one copy passes no matter which one Studio starts first. Every other copy
	returns here, before it requires a module or touches the toolbar.

	The claim is released on unload so a copy loaded later in the same session
	can take over instead of finding a stale lock.
]]
local registry = shared :: any
if registry.__ROVUE_PLUGIN_INSTANCE ~= nil then
	return
end
local instanceToken = {}
registry.__ROVUE_PLUGIN_INSTANCE = instanceToken

plugin.Unloading:Connect(function()
	if registry.__ROVUE_PLUGIN_INSTANCE == instanceToken then
		registry.__ROVUE_PLUGIN_INSTANCE = nil
	end
end)

local Packages = script.Parent.Packages
local Trove = require(Packages.Trove)
local mainTrove = Trove.new()

local Settings = require(script.Parent.Settings)
local Network = require(script.Parent.Network)
local SyncClient = require(script.Parent.SyncClient)
local Panel = require(script.Parent.UI.Panel)
local DiffModal = require(script.Parent.UI.DiffModal)
local TestRunner = require(script.Parent.TestRunner)
local DefaultsProbe = require(script.Parent.DefaultsProbe)

local TOOLBAR_ICON = "rbxassetid://133731501997225"
local TOOLBAR_ICON_DISCONNECTED = "rbxassetid://135012521579303"
local TOOLBAR_ICON_CONNECTED = "rbxassetid://107039251696222"
local ICON_CONNECT = "rbxassetid://7072720722"
local ICON_DISCONNECT = "rbxassetid://7072722963"
local ICON_PUSH = "rbxassetid://7072724260"
local ICON_PULL = "rbxassetid://7072715724"
local SNAPSHOT_CHUNK_SIZE = 200

local settings = Settings.load(plugin)
local networkClient = Network.new(Settings.serverUrl(settings))
local panel
local isSyncActive = false
local toolbarButton
local lastSyncData: any = nil

--[[
	Streams the Studio instance tree to the server in chunks. Used both for the
	automatic snapshot after a handshake and for explicit pulls.
]]
local function sendSnapshot(data: any)
	local snapshot, missingScopes = SyncClient.collectSnapshot(data.sync, data.syncRoots)
	local totalChunks = math.max(1, math.ceil(#snapshot / SNAPSHOT_CHUNK_SIZE))

	for index = 1, totalChunks do
		local chunk = {}
		local first = (index - 1) * SNAPSHOT_CHUNK_SIZE + 1
		local last = math.min(index * SNAPSHOT_CHUNK_SIZE, #snapshot)
		for position = first, last do
			table.insert(chunk, snapshot[position])
		end
		networkClient:Send("STUDIO_SNAPSHOT", {
			instances = chunk,
			chunkIndex = index,
			totalChunks = totalChunks,
		})
	end

	panel.log("info", string.format("Sent %d instance(s) to the server", #snapshot))

	-- A target that does not exist in Studio yet leaves the snapshot without
	-- that subtree, and the reconciliation then lists every instance of it as
	-- new. Saying so keeps a first push from looking like a broken diff.
	if #missingScopes > 0 then
		panel.log(
			"warning",
			string.format(
				"Studio has no %s yet: every instance under it will be created",
				table.concat(missingScopes, ", ")
			)
		)
	end
end

local function startSync()
	if isSyncActive then
		return
	end
	isSyncActive = true
	panel:setVisible(true)
	networkClient:Connect()
end

--[[
	One-shot push/pull.

	Push and Pull are never rejected for being off session. The click is the same
	promise the terminal's push/pull makes: connect, run the transfer, disconnect
	again — and when the server is not up yet, wait for it to come up instead of
	failing. On session the very same flow degenerates to "send and wait", so a
	live session is never torn down by a click.

	The panel only renders the phases (`panel.setActionState`); every decision
	below — when to connect, when the handshake makes a transfer answerable, when a
	phase ends, when the session goes away — belongs here.
]]
type OneShot = {
	-- Panel-side name: "push" or "pull".
	action: string,
	-- Wire-side name: what is sent, and what the matching ACK echoes back.
	wireAction: string,
	-- Which side wins the forced overwrite.
	choice: string,
	-- Whether a session was already running when the click landed. A session the
	-- user (or autoConnect) owns outlives the transfer; a session this flow opened
	-- does not.
	wasSyncActive: boolean,
}

local oneShot: OneShot? = nil

--[[
	Entry-point guard. The panel mutes its own pair while a phase runs, but the
	toolbar button lives outside that seam, so this flag is what makes a double click
	a no-op instead of two transfers queued behind one another.
]]
local oneShotInFlight = false

--[[
	The wait is a poll, not a subscription: SyncClient raises its handshake flag
	from its own message handler and exposes no signal for it. The interval only
	decides how long after a handshake lands the transfer goes out; there is no
	upper bound, by design — the network client retries on its own schedule.
]]
local ONE_SHOT_POLL_SECONDS = 0.05
local shuttingDown = false

--[[
	Ends a queued or running transfer with no result: the session was stopped, the
	handshake was refused, or the plugin is closing. Nothing was sent while the
	flow was still waiting, so there is no outcome to report — the caller keeps the
	logging and the teardown.
]]
local function cancelOneShot(reason: string)
	local pending = oneShot
	if pending == nil then
		return
	end
	oneShot = nil
	panel.setActionState(pending.action, "idle")
	panel.log("warning", string.format("%s (%s)", reason, pending.action))
end

local function stopSync(reason: string?)
	if not isSyncActive then
		return
	end
	isSyncActive = false
	networkClient:Disconnect()
	SyncClient.stop()
	-- A stopped session can never answer a queued transfer, so the flow waiting on
	-- it is cancelled here instead of waiting for a handshake that will not come.
	cancelOneShot(reason or "Sync stopped before the transfer could run")
end

--[[
	Whether the server can answer a forced overwrite yet.

	An open socket is not enough: the answer is built from the session the server
	just created for this connection, and SyncClient only knows that session once
	the handshake has been processed (`IsConnected` is raised there and lowered on
	every other connection state). Sending before that would race the session's own
	setup.
]]
local function transferReady(): boolean
	return networkClient:IsConnected() and SyncClient.IsConnected == true
end

--[[
	A transfer that got its answer — success or error alike. The panel goes back
	to idle and the session goes with it only if this flow opened it.
]]
local function finishOneShot()
	local pending = oneShot
	if pending == nil then
		return
	end
	-- Cleared before the teardown: `stopSync` cancels a pending transfer, and this
	-- one is finished, not cancelled.
	oneShot = nil
	panel.setActionState(pending.action, "idle")
	if not pending.wasSyncActive then
		stopSync("Transfer finished, closing the session it opened")
	end
end

local function runOneShot(action: string, wireAction: string, choice: string)
	if oneShotInFlight then
		-- One transfer at a time. The panel already mutes its pair, so this is the
		-- toolbar's half of the same rule — and the log says what is already
		-- running, because that is the button that is muted.
		panel:setVisible(true)
		local running = "another"
		if oneShot ~= nil then
			running = string.format("a %s", oneShot.action)
		end
		panel.log("warning", string.format("Ignored: %s transfer is already running", running))
		return
	end
	oneShotInFlight = true

	local pending: OneShot = {
		action = action,
		wireAction = wireAction,
		choice = choice,
		-- Read before anything else: a session that is already running belongs to
		-- the user (toolbar toggle, autoConnect) and must outlive this click.
		wasSyncActive = isSyncActive,
	}
	oneShot = pending

	if not networkClient:IsConnected() then
		panel:setVisible(true)
		panel.log("info", string.format("Not connected: waiting for the server, then %s", action))
		panel.setActionState(action, "waiting")
		-- Idempotent while a session is already active, so this one call covers
		-- both "open a session for this click" and "a session is already retrying".
		-- The retry loop has no timeout: an offline server simply keeps the flow
		-- in the waiting phase until it answers.
		startSync()
	end

	task.spawn(function()
		while oneShot == pending do
			if pending.wasSyncActive and networkClient:IsConnected() then
				-- Live session: the socket is enough, exactly like the connected
				-- push/pull of a running sync.
				break
			end
			if transferReady() then
				break
			end
			task.wait(ONE_SHOT_POLL_SECONDS)
		end

		if oneShot ~= pending then
			-- Cancelled while waiting: nothing was sent, and whatever this flow
			-- opened is still ours to close.
			if not pending.wasSyncActive and not shuttingDown then
				stopSync("Transfer cancelled, closing the session it opened")
			end
			oneShotInFlight = false
			return
		end

		panel.setActionState(action, "acting")
		-- A push writes Studio's content out to the disk, so the server needs a
		-- snapshot of the place as it is NOW. The one from the handshake is the
		-- state of the connection, not the state of the place since.
		if action == "push" and lastSyncData ~= nil then
			sendSnapshot(lastSyncData)
		end
		networkClient:Send(wireAction, { choice = choice })
		-- The direction is relative to where the command runs. In Studio, the
		-- working copy is the DataModel: pushing sends Studio's content out to
		-- the disk, pulling brings the disk's content in. The CLI does the
		-- opposite, because there the disk is the working copy.
		panel.log("info", if action == "push"
			then "Asked the server to push Studio content to disk…"
			else "Asked the server to pull disk content into Studio…")

		-- The ACK handler above ends the run; this thread only waits for it, and
		-- hands the entry-point guard back when it happens.
		while oneShot == pending do
			task.wait(ONE_SHOT_POLL_SECONDS)
		end
		oneShotInFlight = false
	end)
end

-- Toolbar ----------------------------------------------------------------
-- One button: its label is fixed at creation, its icon follows the connection
-- state (see below) and its pressed state follows the panel visibility.
local toolbar = plugin:CreateToolbar("Rovue")
toolbarButton = toolbar:CreateButton(
	"Rovue",
	"Open the Rovue menu",
	TOOLBAR_ICON_DISCONNECTED,
	"Rovue"
)

-- The toolbar icon follows the connection state: connected icon when a session
-- is open, base icon otherwise. `PluginToolbarButton` has no icon setter, so the
-- `Icon` property is assigned directly. It is updated on state changes and
-- once at load.
local function updateToolbarIcon()
	toolbarButton.Icon = if networkClient.state == "connected" then TOOLBAR_ICON_CONNECTED else TOOLBAR_ICON_DISCONNECTED
end
mainTrove:Connect(networkClient.OnStateChanged, function()
	updateToolbarIcon()
end)
updateToolbarIcon()

-- Overflow menu -----------------------------------------------------------
--[[
	Below the actions-row threshold the panel shows Connect alone; the "…" in the
	state caption opens this native Studio menu so Push and Pull stay reachable.

	The menu and its actions are built once at load: `PluginAction.Text` is
	read-only for plugins, and rebuilding per click would leak action ids.
	`ShowAsync` yields until the user picks an item (or dismisses it) and returns
	the chosen `PluginAction`; `ActionId` is what maps it back to a command.
--]]
--[[
	One menu per connection state: `PluginAction.Text` is read-only for plugins,
	so a single "Connect" item could never relabel itself to "Disconnect". Two
	menus, both built once at load, give the right label without churning
	action ids per click.
--]]
local OVERFLOW_MENUS = {
	-- Not connected yet: the menu offers Connect. Renamed from "offline" —
	-- the dock has no offline mode any more, only idle and connecting.
	--
	-- Each entry carries the hover text as well: "Push" and "Pull" mean the
	-- opposite things in the CLI and in the plugin, so the direction is spelled
	-- out rather than left to be guessed.
	idle = {
		id = "rovue.overflow.idle",
		items = {
			{ "panel", "Panel", TOOLBAR_ICON, "Open the Rovue panel" },
			{ "connect", "Connect", ICON_CONNECT, "Connect to the Rovue server" },
			{ "push", "Push", ICON_PUSH, "Push Studio's content to the disk" },
			{ "pull", "Pull", ICON_PULL, "Pull the disk's content into Roblox Studio" },
		},
	},
	live = {
		id = "rovue.overflow.live",
		items = {
			{ "panel", "Panel", TOOLBAR_ICON, "Open the Rovue panel" },
			{ "disconnect", "Disconnect", ICON_DISCONNECT, "Disconnect from the Rovue server" },
			{ "push", "Push", ICON_PUSH, "Push Studio's content to the disk" },
			{ "pull", "Pull", ICON_PULL, "Pull the disk's content into Roblox Studio" },
		},
	},
}

local overflowCommands: { [Instance]: string } = {}
local overflowMenus: { [string]: any } = {}

--[[
	Which action the user picked.

	`ShowAsync` is documented to return the selected action, but the action's
	`Triggered` event is the signal that cannot be missed: a menu dismissed
	without a choice fires nothing, and a Studio that returns nil would
	otherwise swallow the whole command with no trace. The event is the source
	of truth, the return value is the fallback.
]]
local lastTriggered: Instance? = nil

for key, spec in pairs(OVERFLOW_MENUS) do
	local menu = plugin:CreatePluginMenu(spec.id, "Rovue", "")
	for _, item in ipairs(spec.items) do
		-- The menu's own icon stays empty (see the CreatePluginMenu call above):
		-- updating `PluginMenu.Icon` to a non-bundled `rbxassetid://` texture
		-- freezes Studio (documented Roblox bug). An action's icon is fixed at
		-- creation, though, so it is safe to set here and never touched again.
		local action = plugin:CreatePluginAction(
			spec.id .. "." .. item[1],
			item[2],
			item[4] or item[2],
			item[3],
			false
		)
		action.Triggered:Connect(function()
			lastTriggered = action
		end)
		menu:AddAction(action)
		overflowCommands[action] = item[1]
	end
	overflowMenus[key] = menu
end

-- One menu at a time: `ShowAsync` belongs to the menu while it is displayed.
local overflowShowing = false

local function chooseOverflowAction(): string?
	if overflowShowing then
		return nil
	end
	-- The live menu is the one that offers Disconnect, so the test is "is a
	-- session being opened or held", not "is the socket up": during the retry
	-- loop `IsConnected()` is false while the dock already says Disconnect.
	local menu = overflowMenus[if (networkClient.state or "idle") == "idle" then "idle" else "live"]
	lastTriggered = nil
	overflowShowing = true
	local picked = menu:ShowAsync()
	overflowShowing = false
	local chosen = lastTriggered or picked
	if chosen == nil then
		return nil
	end
	return overflowCommands[chosen]
end

--[[
	One dispatch for every entry point: the toolbar button and the panel's narrow
	mode "…" affordance open the same menu, so both run the same commands. The
	"panel" command is meaningful from the panel too — it closes it.
]]
local function runMenuCommand(command: string?)
	if command == nil then
		return
	end
	-- The menu is the only entry point for these commands now, so the Output
	-- window says which one ran: a menu that opened but did nothing is visible
	-- there instead of looking like a dead button.
	panel.log("info", string.format("Rovue menu: %s", command))
	if command == "panel" then
		panel:setVisible(not panel:isVisible())
	elseif command == "connect" then
		startSync()
	elseif command == "disconnect" then
		stopSync()
	elseif command == "push" then
		runOneShot("push", "FORCE_OVERWRITE_DISK", "KEEP_STUDIO")
	elseif command == "pull" then
		runOneShot("pull", "FORCE_OVERWRITE_STUDIO", "KEEP_DISK")
	end
end

-- Panel ------------------------------------------------------------------

panel = Panel.new(plugin, networkClient, {
	connect = startSync,
	disconnect = stopSync,
	--[[
		The direction is relative to where the command runs. In Studio the
		working copy is the DataModel, so pushing sends Studio's content out to
		the disk and pulling brings the disk's content in. The CLI does the
		opposite, because there the disk is the working copy.
	]]
	pushToDisk = function()
		runOneShot("push", "FORCE_OVERWRITE_DISK", "KEEP_STUDIO")
	end,
	pullToStudio = function()
		runOneShot("pull", "FORCE_OVERWRITE_STUDIO", "KEEP_DISK")
	end,
	settingsChanged = function(state)
		networkClient:SetVerbose(state.verbose)
		networkClient:SetUrl(Settings.serverUrl(state))
	end,
	visibilityChanged = function(visible: boolean)
		toolbarButton:SetActive(visible)
	end,
}, {
	onOverflow = function()
		runMenuCommand(chooseOverflowAction())
	end,
})

--[[
	The toolbar button opens the overflow menu; the same menu the panel's narrow
	mode "…" affordance uses, so there is one entry point for every command. The
	commands are then dispatched here.
]]
toolbarButton.Click:Connect(function()
	runMenuCommand(chooseOverflowAction())
end)

-- Server messages ---------------------------------------------------------

mainTrove:Connect(networkClient.OnMessage, function(payload: any)
	if type(payload) ~= "table" or payload.action == nil then
		return
	end

	-- Another plugin (a Creator Store copy or a local build) owns the server.
	-- Two plugins applying the same changes would double every edit in the
	-- place, so this session stops instead of retrying forever.
	if payload.action == "STUDIO_SUPERSEDED" then
		local data = payload.data or {}
		local message = string.format(
			"Another Rovue plugin is newer (%s); this session stopped to avoid writing twice.",
			tostring(data.activeVersion or "?")
		)
		networkClient:Warn("[Rovue] " .. message)
		panel.log("warning", message)
		stopSync("Superseded by a newer Rovue plugin")
		return
	end

	if payload.action == "SYNC_HANDSHAKE" then
		local data = payload.data or {}
		-- Kept for the transfers: a push needs the sync scope to photograph the
		-- place, and the handshake is where that scope is announced.
		lastSyncData = data
		panel.setProject(data)
		networkClient:Log("[Rovue Plugin] Received SYNC_HANDSHAKE from server!")

		local targetPlaceId = tonumber(data.placeId) or 0
		if targetPlaceId ~= 0 and game.PlaceId ~= 0 and game.PlaceId ~= targetPlaceId then
			networkClient:Warn(string.format(
				"[Rovue] Place ID mismatch! Configured: %d, Current: %d. Sync aborted to protect place.",
				targetPlaceId,
				game.PlaceId
			))
			panel.log(
				"error",
				string.format(
					"Wrong place: rovue.yaml targets %d but this place is %d.",
					targetPlaceId,
					game.PlaceId
				)
			)
			stopSync("Transfer not started: wrong place")
			return
		end

		local serverVersion = tonumber(data.protocolVersion)
		if serverVersion ~= nil and serverVersion ~= Network.PROTOCOL_VERSION then
			networkClient:Warn(string.format(
				"[Rovue] Protocol mismatch! Server: %s, Plugin: %s. Sync aborted.",
				tostring(serverVersion),
				tostring(Network.PROTOCOL_VERSION)
			))
			panel.log(
				"error",
				string.format(
					"Protocol mismatch: server v%s, plugin v%s. Update the CLI or the plugin.",
					tostring(serverVersion),
					tostring(Network.PROTOCOL_VERSION)
				)
			)
			stopSync("Transfer not started: protocol mismatch")
			return
		end

		panel.log(
			"success",
			string.format("Connected to %s (%s)", tostring(data.name or "Rovue"), tostring(data.syncMode or "?"))
		)

		-- Forced push/pull runs disable reconciliation, so Studio must not open
		-- the diff modal. `REQUEST_SNAPSHOT` still drives explicit pulls.
		if data.reconcile == false then
			return
		end

		-- A forced transfer decides the outcome by itself. The snapshot the
		-- server would diff against is the state from BEFORE it, so sending it
		-- only produces a difference report about a past — and the user reads
		-- that as "the push did not sync". The server asks for a snapshot
		-- itself when it needs one (`REQUEST_SNAPSHOT`).
		if oneShot ~= nil then
			return
		end

		sendSnapshot(data)
	elseif payload.action == "REQUEST_SNAPSHOT" then
		sendSnapshot(payload.data or {})
	elseif payload.action == "DEFAULTS_REQUEST" then
		-- Bookkeeping that keeps the project's defaults true for offline runs:
		-- it is deliberately independent of reconciliation, of the panel being
		-- visible and of the sync mode. The server sends this on connect and may
		-- send it again mid-session when the stored capture belongs to a different
		-- Studio build (`reason == "version-mismatch"`), so it is answered every
		-- time, not once per session.
		local request = payload.data or {}
		DefaultsProbe.run(request.classes, networkClient, panel.log, request.reason)
	elseif payload.action == "SYNC_DIFF_REPORT" then
		local data = payload.data or {}
		local diffs = data.diffs or {}
		if #diffs == 0 then
			return
		end
		--[[
			A one-shot already answered these differences with a forced overwrite.
			Opening the modal would offer a second, conflicting answer to the same
			question — and a "keep Studio" click would undo the very push the
			transfer was asked for — so the choice is suppressed for the length of
			the run. The report is only a trace: it describes the state from
			before the transfer, and the next connect reconciles normally.
		]]
		if oneShot ~= nil then
			-- The report describes the state from before the transfer started,
			-- so it must not read as "there is still something to sync".
			panel.log(
				"info",
				string.format(
					"%d difference(s) between Studio and disk — the %s transfer is applying them",
					#diffs,
					oneShot.action
				)
			)
			return
		end
		panel.log("warning", string.format("%d difference(s) between Studio and disk", #diffs))
		DiffModal.show(plugin, diffs, function(choice)
			if choice == "KEEP_STUDIO" then
				panel.log("info", "Keeping Studio: disk will be overwritten")
				networkClient:Send("RECONCILE_CHOICE", { choice = "KEEP_STUDIO" })
			elseif choice == "KEEP_DISK" then
				panel.log("info", "Keeping disk: Studio will be overwritten")
				networkClient:Send("RECONCILE_CHOICE", { choice = "KEEP_DISK" })
			else
				panel.log("info", "Reconciliation cancelled")
			end
		end)
	elseif payload.action == "ACK" then
		local data = payload.data or {}
		local action = tostring(data.action or "")
		if action == "FORCE_OVERWRITE_STUDIO" or action == "FORCE_OVERWRITE_DISK" then
			if data.status == "success" then
				local count = tonumber(data.nodesCount or data.instancesCount) or 0
				panel.log("success", string.format("%s finished (%d item(s))", action, count))
			else
				panel.log("error", string.format("%s failed: %s", action, tostring(data.error or "unknown error")))
			end
		elseif data.status == "error" then
			panel.log("error", tostring(data.error or "The server reported an error"))
		end

		--[[
			Completion is keyed on the action the transfer was sent under, so a
			queued one-shot is ended by its own ACK — success or error alike — and
			by nothing else: an ACK naming another action (or none) has been logged
			above and is left alone. An ACK for the *other* forced overwrite cannot
			be mistaken for this one, which is why the name is compared rather than
			"any ACK ends the run".

			The server answers a push only after every instance it broadcast has
			been queued ahead of this ACK on the same per-client channel, so the
			DataModel is already up to date by the time the session closes.
		]]
		if oneShot ~= nil and action == oneShot.wireAction then
			finishOneShot()
		end
	end
end)

-- Lifecycle --------------------------------------------------------------

SyncClient.init(networkClient)
DiffModal.init(plugin)
TestRunner.init(networkClient, SyncClient)

if settings.autoConnect then
	panel.log("info", "Auto-connecting (disable it in the panel settings)")
	startSync()
end

plugin.Unloading:Connect(function()
	shuttingDown = true
	-- Cancelled before the panel goes: a flow parked on the server must not wake
	-- up after the unload and tear down an already destroyed plugin.
	cancelOneShot("Plugin closed before the transfer finished")
	networkClient:Disconnect()
	SyncClient.destroy()
	panel.destroy()
	for _, menu in pairs(overflowMenus) do
		menu:Destroy()
	end
	mainTrove:Clean()
end)
