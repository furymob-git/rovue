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
local SNAPSHOT_CHUNK_SIZE = 200

local settings = Settings.load(plugin)
local networkClient = Network.new(Settings.serverUrl(settings))
local panel
local isSyncActive = false
local toggleButton
local panelButton
local pushButton
local pullButton

--[[
	Streams the Studio instance tree to the server in chunks. Used both for the
	automatic snapshot after a handshake and for explicit pulls.
]]
local function sendSnapshot(data: any)
	local snapshot = SyncClient.collectSnapshot(data.sync, data.syncRoots)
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
end

local function startSync()
	if isSyncActive then
		return
	end
	isSyncActive = true
	toggleButton:SetActive(true)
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
	toolbar pair lives outside that seam, so this flag is what makes a double click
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
	toggleButton:SetActive(false)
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
		networkClient:Send(wireAction, { choice = choice })
		panel.log("info", if action == "push"
			then "Asked the server to push disk content into Studio…"
			else "Asked the server to pull Studio content to disk…")

		-- The ACK handler above ends the run; this thread only waits for it, and
		-- hands the entry-point guard back when it happens.
		while oneShot == pending do
			task.wait(ONE_SHOT_POLL_SECONDS)
		end
		oneShotInFlight = false
	end)
end

-- Toolbar ----------------------------------------------------------------
local toolbar = plugin:CreateToolbar("Rovue")
toggleButton = toolbar:CreateButton(
	"RovueToggleSync",
	"Start or stop the Rovue sync session",
	TOOLBAR_ICON,
	"Rovue Sync"
)
panelButton = toolbar:CreateButton(
	"RovuePanelButton",
	"Open the Rovue panel (status, actions, settings)",
	TOOLBAR_ICON,
	"Panel"
)
pushButton = toolbar:CreateButton(
	"RovuePushButton",
	"Push disk content to Roblox Studio",
	TOOLBAR_ICON,
	"Push"
)
pullButton = toolbar:CreateButton(
	"RovuePullButton",
	"Pull Roblox Studio content to disk",
	TOOLBAR_ICON,
	"Pull"
)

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
	idle = {
		id = "rovue.overflow.idle",
		items = { { "connect", "Connect" }, { "push", "Push" }, { "pull", "Pull" } },
	},
	live = {
		id = "rovue.overflow.live",
		items = { { "disconnect", "Disconnect" }, { "push", "Push" }, { "pull", "Pull" } },
	},
}

local overflowCommands: { [Instance]: string } = {}
local overflowMenus: { [string]: any } = {}

for key, spec in pairs(OVERFLOW_MENUS) do
	local menu = plugin:CreatePluginMenu(spec.id, "Rovue", "")
	for _, item in ipairs(spec.items) do
		-- Empty icon on purpose: `rbxassetid://` textures in a PluginMenu freeze
		-- Studio (acknowledged Roblox bug), and an empty string is the safe default.
		local action = plugin:CreatePluginAction(spec.id .. "." .. item[1], item[2], item[2], "", false)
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
	overflowShowing = true
	local picked = menu:ShowAsync()
	overflowShowing = false
	if picked == nil then
		return nil
	end
	return overflowCommands[picked]
end

-- Panel ------------------------------------------------------------------

panel = Panel.new(plugin, networkClient, {
	connect = startSync,
	disconnect = stopSync,
	pushToStudio = function()
		runOneShot("push", "FORCE_OVERWRITE_STUDIO", "KEEP_DISK")
	end,
	pullToDisk = function()
		runOneShot("pull", "FORCE_OVERWRITE_DISK", "KEEP_STUDIO")
	end,
	settingsChanged = function(state)
		networkClient:SetVerbose(state.verbose)
		networkClient:SetUrl(Settings.serverUrl(state))
	end,
	visibilityChanged = function(visible: boolean)
		panelButton:SetActive(visible)
	end,
}, {
	onOverflow = function()
		local command = chooseOverflowAction()
		if command == "connect" then
			startSync()
		elseif command == "disconnect" then
			stopSync()
		elseif command == "push" then
			runOneShot("push", "FORCE_OVERWRITE_STUDIO", "KEEP_DISK")
		elseif command == "pull" then
			runOneShot("pull", "FORCE_OVERWRITE_DISK", "KEEP_STUDIO")
		end
	end,
})

toggleButton.Click:Connect(function()
	if isSyncActive then
		stopSync()
	else
		startSync()
	end
end)

panelButton.Click:Connect(function()
	panel:setVisible(not panel:isVisible())
end)

--[[
	Toolbar and panel share one entry point: the buttons are never rejected for
	being off session, they run the same one-shot promise the panel's own buttons
	run. `runOneShot` holds the guard that keeps a double click to one transfer.
]]
pushButton.Click:Connect(function()
	runOneShot("push", "FORCE_OVERWRITE_STUDIO", "KEEP_DISK")
end)

pullButton.Click:Connect(function()
	runOneShot("pull", "FORCE_OVERWRITE_DISK", "KEEP_STUDIO")
end)

-- Server messages ---------------------------------------------------------

mainTrove:Connect(networkClient.OnMessage, function(payload: any)
	if type(payload) ~= "table" or payload.action == nil then
		return
	end

	if payload.action == "SYNC_HANDSHAKE" then
		local data = payload.data or {}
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
			the run. The differences are still reported, and the next connect
			reconciles normally.
		]]
		if oneShot ~= nil then
			panel.log("warning", string.format(
				"%d difference(s) between Studio and disk — the %s transfer decides them",
				#diffs,
				oneShot.action
			))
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
