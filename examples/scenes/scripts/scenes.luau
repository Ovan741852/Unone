--!strict
-- Copy into scripts/. Only presentation depends on host receipts.
type Set = {[string]: boolean}
type Holds = {[string]: "preload" | "load"}
type Receipt = {read state: string, read requested: string?, read error: string?}
type Curtain = {
	kind: "panel", id: string, rect: {x: number, y: number, width: number, height: number},
	style: {background: {number}},
}
type Cover = {kind: "screen", id: string, node: string, children: {Curtain}}
type Host = {
	read assets: {
		read load: (string) -> any, read request: (string) -> (), read release: (string) -> (),
		read status: (string) -> Receipt,
		read groups: {read setOwner: (string, Holds) -> (), read status: (string) -> Receipt, read retry: (string) -> ()},
	},
	read ui: {read setRoot: (Cover) -> boolean}?,
}
export type Declaration = {
	start: string, scenes: {[string]: {bundles: {string}, next: {string}?, fetch: {string}?}},
	bundles: {[string]: {string}}, loose: {string}?, data: {string}?, deferred: {string}?,
}
-- bundles: more of them for this change alone, for what depends on a save or on where somebody comes from.
-- close, open: seconds for this change alone, in place of the ones given to create.
export type FetchOptions = {bundles: {string}}
export type Options = {assets: {string}?, bundles: {string}?, with: any?, close: number?, open: number?}
type Config = {
	enter: {[string]: (Options) -> ()}?, build: {[string]: (Options) -> boolean}?,
	-- false: the game shows curtain() itself, as the last child of its own root.
	cover: (((number, string) -> ()) | false)?, close: number?, open: number?, declaration: Declaration?,
	-- Seconds after which the scene opens without what is still missing. Only for games that can draw without it.
	-- What is missing is asked for again all the while: as its build goes on, and once it is open.
	patience: number?,
}
type Need = {name: string, options: Options, groups: Set, data: Set, total: number}
-- since: seconds since something last arrived. share: how much is there, 0..1; it creeps on while a large file says nothing.
type Progress = {ready: number, total: number, error: string?, stuck: boolean, since: number, share: number}
local function empty(total: number): Progress return {ready=0, total=total, stuck=false, since=0, share=0} end

local function create(api: Host, config: Config, declaration: Declaration?)
	local assets, groups = api.assets, api.assets.groups
	local given = declaration or config.declaration
	local plan: Declaration = given or assets.load("data://unone/scenes")
	local owner = {}
	local close, open = config.close or 0.22, config.open or 0.28
	assert(close >= 0 and open >= 0, "negative transition duration")
	local loose: Set, deferred: Set, dataIds: Set = {}, {}, {}
	for _, id in plan.data or {} do dataIds[id] = true end
	for _, id in plan.loose or {} do loose[id] = true end
	for _, id in plan.deferred or {} do deferred[id] = true end
	local function isData(id: string): boolean
		return dataIds[id] or deferred[id] or (not plan.data and string.sub(id, 1, 7) == "data://")
	end
	-- Older hosts reject unknown API members on lookup.
	local hint = rawget(assets :: any, "fetchBundle") :: ((string) -> ())?
	local function choices(name: string)
		local ids = assert(plan.bundles[name], "unknown bundle " .. name)
		if not given then return end
		for _, id in ids do
			if isData(id) or string.sub(id, 1, 8) ~= "audio://" then loose[id] = true end
		end
	end
	for _, scene in plan.scenes do
		for _, name in scene.fetch or {} do choices(name) end
	end
	local headless = false
	if given then
		-- Source runs have no exported group registry. Probe only an explicit test declaration.
		local name = next(plan.bundles)
		if name then
			local ok, result = pcall(groups.status, name)
			headless = not ok and string.find(tostring(result), "IMAGE_GROUP_UNKNOWN", 1, true) ~= nil
		end
	end
	local function need(name: string, options: Options?): Need
		local scene = assert(plan.scenes[name], "unknown scene " .. name)
		local g: Set, d: Set = {}, {}
		for _, list in {scene.bundles, if options and options.bundles then options.bundles else {}} do
			for _, bundle in list do
				local entries = assert(plan.bundles[bundle], "unknown bundle " .. bundle)
				if not headless then g[bundle] = true end
				for _, id in entries do
					if deferred[id] or (not plan.deferred and isData(id)) then d[id] = true end
				end
			end
		end
		if options and options.assets then
			for _, id in options.assets do
				assert(loose[id], "unknown loose asset " .. id)
				if deferred[id] or (not plan.deferred and isData(id)) then d[id] = true
				elseif not headless and not isData(id) then g[id] = true end
			end
		end
		local selectors = 0
		for _ in g do selectors += 1 end
		local count = selectors
		for _ in d do count += 1 end
		assert(selectors <= 4096, "scene exceeds 4096 active picture selectors")
		return {name=name, options=options or {}, groups=g, data=d, total=count}
	end

	-- The loading screen left with the start scene's pictures in. Their receipts follow a round trip later:
	-- waiting for them would flash the curtain between that screen and the game.
	local boot: Set = {}
	for _, bundle in assert(plan.scenes[plan.start], "unknown start scene").bundles do boot[bundle] = true end
	local holds: Holds, requested: Set = {}, {}
	local fresh: Set = {}
	local retries: {[string]: {delay: number, at: number}} = {}
	local clock = 0
	local function acquire(target: Need, mode: "preload" | "load", keep: Need?): boolean?
		local wanted: Holds = if keep then {} else table.clone(holds)
		local data: Set = if keep then {} else table.clone(requested)
		local count = 0
		for _ in wanted do count += 1 end
		for id in target.groups do
			if not wanted[id] then count += 1 end
			if not holds[id] then
				-- Large releases can take several input frames. Wait out the previous ready receipt.
				local row = groups.status(id)
				if row.requested == "unload" and row.state == "ready" then return false end
				fresh[id] = true
			end
			if mode == "load" or not wanted[id] then wanted[id] = mode end
		end
		-- A speculative hold must never crowd out the active scene.
		if count > 4096 then return nil end
		if keep then
			for id in keep.groups do
				if holds[id] and not wanted[id] and count < 4096 then
					wanted[id] = "preload"
					count += 1
				end
			end
			for id in keep.data do if requested[id] then data[id] = true end end
		end
		for id in target.data do data[id] = true end
		groups.setOwner("scenes/" .. tostring(owner), wanted)
		for id in holds do if not wanted[id] then retries[id] = nil end end
		for id in requested do
			if not data[id] then assets.release(id); retries[id] = nil end
		end
		for id in data do if not requested[id] then assets.request(id) end end
		holds, requested = wanted, data
		return true
	end

	local function poll(target: Need, progress: Progress, dt: number): boolean
		local ready, failure = 0, nil :: string?
		for _, set in {target.groups, target.data} do
			local group = set == target.groups
			for id in set do
				local row = if group then groups.status(id) else assets.status(id)
				-- setOwner changes requested immediately, but the receipt is still the old one.
				local known = group and boot[id]
				if group and fresh[id] and not known and row.state ~= "unsupported" then continue end
				if known or row.state == "ready" or (group and row.state == "unsupported") then
					ready += 1
					retries[id] = nil
				elseif row.state == "error" or row.state == "failed" then
					failure = failure or (id .. ": " .. (row.error or row.state))
					local retry = retries[id]
					if not retry then
						retries[id] = {delay=0.25, at=clock+0.25}
					elseif clock >= retry.at then
						if group then groups.retry(id) else assets.request(id) end
						retry.delay = math.min(5, retry.delay * 2)
						retry.at = clock + retry.delay
					end
				end
			end
		end
		progress.since = if ready == progress.ready then progress.since + dt else 0
		progress.ready, progress.error = ready, failure
		local coming = if ready < target.total then 0.8 * (1 - math.exp(-progress.since / 5)) else 0
		progress.share = if target.total == 0 then 1 else (ready + coming) / target.total
		return ready == target.total
	end

	local current: string?, target: Need? = nil, nil
	local queue: {Need} = {}
	local ahead = 1
	local pending: {string} = {}
	-- Held back only while a scene opens. After that the player waits for a quiet line by itself.
	local function fetch(options: FetchOptions)
		for _, name in options.bundles do
			choices(name)
			if hint and not headless and not table.find(pending, name) then table.insert(pending, name) end
		end
		if hint and current and not target then
			for _, name in pending do hint(name) end
			table.clear(pending)
		end
	end
	local warming, crowded = false, false
	local failing = 0
	local progress, background = empty(0), empty(0)
	-- The scene that opened, or is being built, without all of its files.
	local missing: Need? = nil
	local phase, k, elapsed = "idle", 1, 0
	local covered, started = false, false
	local shown, shut = 0, nil :: number?
	local function panel(): Curtain
		return {kind="panel", id="curtain", rect={x=0,y=0,width=100,height=100}, style={background={0,0,0,shown}}}
	end
	local function cover(amount: number, name: string)
		shown = amount
		if config.cover then config.cover(amount, name)
		elseif config.cover == nil and api.ui then
			api.ui.setRoot({kind="screen", id="transition", node="transition", children={panel()}})
		end
		covered = amount > 0
		if amount >= 1 and target then shut = shut or 0 end
	end
	local function go(name: string, options: Options?)
		local nextScene = need(name, options)
		assert((nextScene.options.close or 0) >= 0 and (nextScene.options.open or 0) >= 0, "negative transition duration")
		if current == nil then k = 1 end
		target, phase, elapsed, started = nextScene, "closing", 0, false
		progress, missing, shut = empty(nextScene.total), nil, nil
		table.clear(queue)
		ahead, warming = 1, false
	end
	local function prepare(name: string, options: Options?)
		table.insert(queue, need(name, options))
	end
	local function update(dt: number)
		local t = target
		if not t and not queue[ahead] and not missing then return end
		clock += dt
		table.clear(fresh)
		if missing and poll(missing, progress, dt) then missing = nil end
		if not t then
			local nextScene = queue[ahead]
			if not nextScene then return end
			if not warming then
				local acquired = acquire(nextScene, "preload", nil)
				if acquired == false then return end
				warming, failing = acquired == true, 0
			end
			local done = not warming or poll(nextScene, background, dt)
			-- What cannot be fetched ahead is asked for again when somebody goes there.
			if background.error then failing += dt end
			if done or failing >= 15 then
				ahead += 1
				warming, failing = false, 0
				if not queue[ahead] then table.clear(queue); ahead = 1 end
			end
			return
		end
		elapsed += dt
		if shut then shut += dt end
		progress.stuck = elapsed >= 20
		local name = t.name
		if phase == "closing" then
			local seconds = t.options.close or close
			local left = (1-k)*seconds
			if dt + 1e-9 < left then
				if not started then started = acquire(t, "load", nil) == true end
				k += dt/seconds
				cover(k, name)
				return
			end
			dt = math.max(0, dt-left)
			k = 1
			local keep: Need = {name=name, options={}, groups={}, data={}, total=0}
			for _, nextName in plan.scenes[name].next or {} do
				local n = need(nextName, nil)
				for id in n.groups do keep.groups[id] = true end
				for id in n.data do keep.data[id] = true end
			end
			if not acquire(t, "load", keep) then cover(1, name); return end
			for _, nextName in plan.scenes[name].next or {} do prepare(nextName, nil) end
			phase, crowded = "waiting", next(keep.groups) ~= nil
		end
		if phase == "waiting" then
			local whole = poll(t, progress, dt)
			if not whole and elapsed < (config.patience or math.huge) then
				-- What was fetched ahead may fill the picture budget: this scene comes first.
				if progress.error and crowded then
					crowded = acquire(t, "load", {name=name, options={}, groups={}, data={}, total=0}) ~= true
				end
				cover(1, name)
				return
			end
			if not whole then missing = t end
			local first = current == nil
			current, phase = name, "building"
			table.clear(boot)
			local enter = config.enter and config.enter[name]
			if enter then enter(t.options) end
			if target ~= t then return end
			if first then k = 0 end
		end
		if phase == "building" then
			local build = config.build and config.build[name]
			local done = not build or build(t.options)
			if target ~= t then return end
			if not done then k = 1; cover(1, name); return end
			phase = "opening"
		end
		local seconds = t.options.open or open
		k = if seconds == 0 then 0 else math.max(0, k-dt/seconds)
		if k < 1e-8 then k = 0 end
		if k > 0 or covered then cover(k, name) end
		if k == 0 and target == t then
			target, phase, progress.stuck = nil, "idle", false
			fetch({bundles=plan.scenes[name].fetch or {}})
		end
	end
	-- Whether all of a bundle is in memory.
	local function has(bundle: string): boolean
		if headless then return true end
		local state = groups.status(bundle).state
		if state ~= "ready" and state ~= "unsupported" then return false end
		for _, id in plan.bundles[bundle] do
			if (deferred[id] or (not plan.deferred and isData(id))) and assets.status(id).state ~= "ready" then return false end
		end
		return true
	end
	return {
		open=go, prepare=prepare, fetch=fetch, update=update,
		current=function() return current end,
		coming=function() return if target then target.name else nil end,
		busy=function() return target ~= nil end,
		status=function() return progress end,
		has=has,
		-- Seconds since the cover closed over everything in this change. Nil until it has.
		shut=function() return shut end,
		curtain=function(): Curtain? return if shown > 0 then panel() else nil end,
	}
end

-- The plan the game was exported with. A run from the sources has none: it gives `source`, and false.
local function planned(api: Host, source: (() -> Declaration)?): (Declaration?, boolean)
	local ok, plan = pcall(api.assets.load, "data://unone/scenes")
	if ok and plan then return plan, true end
	return if source then source() else nil, false
end

export type Controller = typeof(create(nil :: never, {}))
return {create=create, planned=planned}
