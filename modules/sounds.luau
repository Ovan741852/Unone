--!nonstrict
-- Every sound of a game (docs/sounds.md): what is asked for, what is heard, how loud it is. It knows no limit, no ducking, no music
-- and no pause: those are rules, small tables that come and go (`sound-rules` has the usual ones).
--
--   local Sounds, Rules = require("./unone/sounds"), require("./unone/sound-rules")
--   local s = Sounds.open(api, {step = {volume = .4}, night = {group = "songs", loop = true}}, {Rules.gap("step", .2)})
--   s:play("step")
--   s:update(dt) -- once a tick
--
-- A sound (x) is a plain table that belongs to the game and its rules. What this module notes about it is kept apart (voices).
local lengths: any = require("./sound-lengths")
local Sounds: any = {}
Sounds.__index = Sounds
local ALL = "*"

-- Which of two sounds of one tick is decided first: the heavier, else the louder. A limit then leaves out the least. A game that
-- wants another order puts its own function in `first`.
function Sounds.heaviest(a: any, b: any, loudA: number, loudB: number): boolean?
	if a.weight ~= b.weight then return a.weight > b.weight end
	return if loudA ~= loudB then loudA > loudB else nil
end
-- Mistakes in the game's own list are said at once, not when the sound is first asked for.
local function check(audio: any, events: any)
	for name, event in events do
		local group = event.group or "sfx"
		if group ~= name and events[group] then error(`{group} is a sound and the group of {name}: call one of them something else`, 3) end
		for _, file in event.files or {event.file or name} do
			if not event.length and not audio.length(file) then
				error(`the sound {name}: no length is known of {file}. Is it in the asset manifest? Then run: game project modules`, 3)
			end
		end
	end
end
-- `audio` is all this module knows of an engine: start (nil when there is no room), set, pause, resume, stop, and how long a file plays.
function Sounds.new(audio: any, events: any)
	check(audio, events)
	return setmetatable({
		first = Sounds.heaviest, audio = audio, events = events, rules = {}, active = {}, asked = {}, heard = {}, voices = {},
		holds = {}, last = {}, now = 0, count = 0,
	}, Sounds)
end
local function id(file: string): string return if string.find(file, "://", 1, true) then file else "audio://" .. file end
-- The engine reports these refusals as runtime errors, including in SDKs that already shipped. Inspect only the reason line.
local function engineReason(fault: any): string
	return tostring(fault):match("^runtime error: ([^\r\n]+)") or ""
end

function Sounds.open(api: any, events: any, rules: {any}?)
	local audio, live, hasSfx = api.audio, 0, true
	local self = Sounds.new({
		start = function(x, out, defaultGroup)
			if live >= 60 then return nil end -- the engine takes 64 at once, and the game may want a few for itself
			local useDefault = defaultGroup and x.group == "sfx"
			local category = x.group
			if useDefault and not hasSfx then category = nil end
			local begin = if x.loop then audio.loop else audio.voice
			local asset = id(x.file or x.name)
			local options = {volume = out.volume, speed = out.speed, pan = out.pan, category = category}
			local ok, handle = pcall(begin, asset, options)
			if not ok and useDefault and hasSfx and engineReason(handle):match("^AUDIO_CATEGORY_UNKNOWN: 'sfx' ") then
				hasSfx, options.category = false, nil -- the default still groups the module's rules
				ok, handle = pcall(begin, asset, options)
			end
			if not ok then
				if engineReason(handle):match("^No more than %d+ loops may play at once;") then return nil end
				error(handle, 0)
			end
			if handle then live += 1 end
			return handle
		end,
		set = audio.set, pause = audio.pause, resume = audio.resume,
		stop = function(handle)
			audio.stop(handle)
			live -= 1
		end,
		length = function(file)
			local long = lengths[id(file)]
			return if long then long + .05 else nil -- it reaches the speaker a frame or two after it was asked for
		end,
	}, events)
	for _, rule in rules or {} do self:add(rule) end
	return self
end

-- What a rule is about: an event, a group, whatever its function says yes to, or everything.
local function about(on: any, x: any): boolean
	return on == nil or on == x.name or on == x.group or (type(on) == "function" and on(x) == true)
end
-- Every hook of every rule is called here. A rule taken off by the one before it is not asked any more.
local function call(self: any, hook: string, x: any, ...: any): string?
	for _, rule in table.clone(self.rules) do
		if rule[hook] and about(rule.on, x) and self.active[rule] then
			local why = rule[hook](rule, x, ...)
			if why and hook == "ask" then return `{rule.name}: {why}` end
		end
	end
	return nil
end
function Sounds:add(rule: any)
	table.insert(self.rules, rule)
	self.active[rule] = true
	if rule.added then rule:added(self) end
	return rule
end
function Sounds:remove(rule: any)
	if not self.active[rule] then return end
	self.active[rule] = nil
	table.remove(self.rules, table.find(self.rules, rule) :: number)
	if rule.removed then rule:removed(self) end
	self:free(rule)
end

-- Asks for a sound and gives it back. Whether it is heard is decided in update, when all of a tick are known.
function Sounds:play(name: string, how: any?)
	local event = self.events[name] or error("no sound is called " .. name, 2)
	local defaultGroup = event.group == nil and (not how or how.group == nil)
	local x = {group = "sfx", volume = 1, speed = 1, pan = 0, weight = 1}
	for k, v in event do x[k] = v end
	for k, v in how or {} do x[k] = v end
	x.name, x.asked = name, self.now
	self.count += 1
	table.insert(self.asked, {x = x, n = self.count, due = self.now + (x.after or 0), defaultGroup = defaultGroup})
	return x
end
local function waiting(self: any, x: any): number?
	for i, one in self.asked do if one.x == x then return i end end
	return nil
end
-- "asked", "heard", "going" (it fades out), or nil: over, or never heard.
function Sounds:state(x: any): string?
	local v = self.voices[x]
	if v then return if v.fall or (self.leaving and self.leaving[x]) then "going" else "heard" end
	return if waiting(self, x) then "asked" else nil
end
-- What is heard, oldest first; with "asked", what still waits to be decided.
function Sounds:list(on: any?, state: string?): {any}
	local out = {}
	if state == "asked" then
		for _, one in self.asked do if about(on, one.x) then table.insert(out, one.x) end end
		return out
	end
	for _, x in self.heard do
		if about(on, x) and not (self.leaving and self.leaving[x] == 0) then table.insert(out, x) end
	end
	return out
end
-- Why the last one of this name asked for was not heard; nil when it was.
function Sounds:why(name: string): string?
	local last = self.last[name]
	return if last then last.why else nil
end
local function answer(self: any, one: any, why: string?)
	local last = self.last[one.x.name]
	if not last or last.n < one.n then self.last[one.x.name] = {n = one.n, why = why} end
end
local function finish(self: any, x: any)
	local v = self.voices[x]
	if not v then return end
	self.voices[x] = nil
	table.remove(self.heard, table.find(self.heard, x) :: number)
	self.audio.stop(v.handle)
	call(self, "ended", x, self)
end
-- Ends a sound, at once or in `fade` seconds; one that still waits is called off. Said in `ask`, it is to make room for the new one: it
-- happens only when that is heard, and the rules asked after this one see it as done.
function Sounds:stop(x: any, fade: number?)
	local v, i, over = self.voices[x], waiting(self, x), math.max(0, fade or 0)
	if v and self.leaving then
		self.leaving[x] = math.min(self.leaving[x] or math.huge, over)
	elseif i then
		answer(self, table.remove(self.asked, i), "called off")
	elseif v and over == 0 then
		finish(self, x)
	elseif v and not v.fall then
		v.fall = {is = 1, rate = 1 / over}
	end
end

local function level(self: any, on: any): number
	local lowest = 1
	for _, h in self.holds[on] or {} do lowest = math.min(lowest, h.is) end
	return lowest
end
-- What `on` is about (nil: everything) is as loud as the lowest anyone holds it at. Everybody's hold moves by itself, there in `fade`
-- seconds, and everybody lets go of his own only.
function Sounds:hold(owner: any, on: any, to: number, fade: number?)
	local held = self.holds[on or ALL] or {}
	self.holds[on or ALL] = held
	local h = held[owner] or {is = level(self, on or ALL), to = 1, rate = 0, fade = 0} -- it sets out from where the others have it
	held[owner] = h
	if h.to ~= to then h.to, h.rate = to, math.abs(to - h.is) / math.max(fade or 0, 1e-9) end
	h.fade, h.free = fade or 0, false
	if h.fade <= 0 then h.is = to end
end
function Sounds:free(owner: any, on: any?)
	for name, held in self.holds do
		if held[owner] and (on == nil or on == name) then
			self:hold(owner, name, 1, held[owner].fade)
			held[owner].free = true
		end
	end
end
local function glide(self: any, dt: number)
	for _, held in self.holds do
		for owner, h in held do
			h.is = if h.is < h.to then math.min(h.to, h.is + h.rate * dt) else math.max(h.to, h.is - h.rate * dt)
			if h.free and h.is == 1 then held[owner] = nil end
		end
	end
end
-- What goes to the speaker now: the sound as it is, what the rules make of it, and what is held. It is worked out anew every tick,
-- so nothing a rule did has to be undone when it goes.
local function mix(self: any, x: any): any
	local out = {volume = x.volume, speed = x.speed, pan = x.pan, paused = false}
	call(self, "mix", x, out, self)
	for on in self.holds do if on == ALL or about(on, x) then out.volume *= level(self, on) end end
	out.volume, out.pan = math.clamp(out.volume, 0, 1), math.clamp(out.pan, -1, 1) -- the engine takes no more
	return out
end
-- How far it has come in, or gone.
local function part(v: any): number return math.min(1, v.rise) * (if v.fall then v.fall.is else 1) end
-- How loud a sound is just now, or would be once it is there.
function Sounds:loudness(x: any): number
	local out, v = mix(self, x), self.voices[x]
	return if out.paused then 0 elseif v then out.volume * part(v) else out.volume
end

local function advance(self: any, dt: number)
	for _, x in table.clone(self.heard) do
		local v = self.voices[x]
		if not v or v.out.paused then continue end
		v.played += dt * v.out.speed
		if v.fall then
			v.fall.is = math.max(0, v.fall.is - v.fall.rate * dt)
		else -- once it goes it does not get louder any more
			v.rise += if x.rise then dt / x.rise else 1
		end
		if (v.fall and v.fall.is <= 0) or (not x.loop and v.played >= x.length - 1e-6) then finish(self, x) end
	end
end
local function start(self: any, x: any, defaultGroup: boolean): string?
	local file = x.file or x.name
	if not x.loop then x.length = x.length or self.audio.length(file) end
	if not x.loop and not x.length then return `no length is known of {file}` end
	local out = mix(self, x)
	if x.rise then out.volume = 0 end
	local handle = self.audio.start(x, out, defaultGroup)
	if not handle then return "the engine has no room" end
	if out.paused then self.audio.pause(handle) end
	self.voices[x] = {handle = handle, out = out, played = 0, rise = if x.rise then 0 else 1}
	table.insert(self.heard, x)
	call(self, "played", x, self)
	return nil
end
-- Those the rules sent away for a new one: at once before it starts, slowly after it did.
local function clear(self: any, leaving: any, now: boolean)
	for _, x in table.clone(self.heard) do
		if leaving[x] and (leaving[x] == 0) == now then self:stop(x, leaving[x]) end
	end
end
local function decide(self: any)
	local due = {}
	for _, one in self.asked do
		if one.due <= self.now + 1e-6 then
			one.loud = self:loudness(one.x)
			table.insert(due, one)
		end
	end
	table.sort(due, function(a, b)
		local first = self.first(a.x, b.x, a.loud, b.loud)
		return if first == nil then a.n < b.n else first
	end)
	for _, one in due do
		local i = waiting(self, one.x)
		if not i then continue end -- called off by what was decided before it
		table.remove(self.asked, i)
		self.leaving = {}
		local why, leaving = call(self, "ask", one.x, self), self.leaving
		self.leaving = nil
		if not why then
			clear(self, leaving, true)
			why = start(self, one.x, one.defaultGroup)
		end
		if not why then clear(self, leaving, false) end
		answer(self, one, why)
	end
end
local function send(self: any, x: any)
	local out, v = mix(self, x), self.voices[x]
	if not v then return end -- a rule ended it
	out.volume *= part(v)
	local was = v.out
	if math.abs(out.volume - was.volume) > .0005 or (out.volume == 0) ~= (was.volume == 0) or out.speed ~= was.speed
		or math.abs(out.pan - was.pan) > .005 then
		self.audio.set(v.handle, {volume = out.volume, speed = out.speed, pan = out.pan})
	else
		out.volume, out.pan = was.volume, was.pan
	end
	if out.paused ~= was.paused then (if out.paused then self.audio.pause else self.audio.resume)(v.handle) end
	v.out = out
end
function Sounds:update(dt: number)
	self.now += dt
	advance(self, dt)
	for _, rule in table.clone(self.rules) do if rule.update and self.active[rule] then rule:update(dt, self) end end
	decide(self)
	glide(self, dt)
	for _, x in table.clone(self.heard) do send(self, x) end
end
return Sounds
