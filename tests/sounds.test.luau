--!nonstrict
-- modules/sounds.luau and modules/sound-rules.luau (docs/sounds.md) with a pretended speaker in place of the engine.
local Sounds, Rules = require("./unone/sounds"), require("./unone/sound-rules")
local TICK = 1 / 60

local function near(a: number, b: number, what: string, by: number?)
	if math.abs(a - b) > (by or .012) then error(`{what}: {a} is not about {b}`, 2) end
end
local function yes(ok: any, what: string) if not ok then error(what, 2) end end

local E = {
	hit = {length = .3, volume = .5},
	blow = {length = 1, weight = 2},
	line = {length = 2, group = "voice"},
	cart = {loop = true, volume = .5},
	a = {group = "music", loop = true},
	b = {group = "music", loop = true},
	c = {group = "music", loop = true},
	gem = {group = "gems", length = 9},
	coin = {length = 9},
}
-- What the game would hear: `loud(name)` now, `of(name)` everything that was started under it, in order.
local function desk(rules: {any}?, room: number?): (any, any)
	local d: any = {all = {}}
	local s = Sounds.new({
		length = function(file) return if file == "nowhere" then nil else 1 end,
		start = function(x, out)
			if room and #d.all >= room then return nil end
			local h = {x = x, first = table.clone(out), volume = out.volume, speed = out.speed, pan = out.pan}
			table.insert(d.all, h)
			return h
		end,
		stop = function(h)
			assert(not h.stopped, "stopped twice")
			h.stopped = true
		end,
		set = function(h, out)
			assert(not h.stopped, "changed after its end")
			h.volume, h.speed, h.pan = out.volume, out.speed, out.pan
		end,
		pause = function(h) h.paused = true end,
		resume = function(h) h.paused = false end,
	}, E)
	for _, rule in rules or {} do s:add(rule) end
	function d.of(name)
		local out = {}
		for _, h in d.all do if h.x.name == name then table.insert(out, h) end end
		return out
	end
	function d.loud(name)
		local sum = 0
		for _, h in d.of(name) do if not h.stopped and not h.paused then sum += h.volume end end
		return sum
	end
	function d.run(seconds) for _ = 1, math.max(1, math.round(seconds / TICK)) do s:update(TICK) end end
	return s, d
end
local function never(name: string): any return {name = "no", on = name, ask = function() return "never" end} end
local function here() return 0, 0 end

-- The list of sounds: mistakes are said when the game starts.
do
	local port = {length = function(file) return if file == "nowhere" then nil else 1 end}
	yes(not pcall(Sounds.new, port, {music = {}, a = {group = "music"}}), "one word for a sound and for the group of another")
	yes(pcall(Sounds.new, port, {cart = {group = "cart"}}), "a sound may be a group of its own")
	yes(not pcall(Sounds.new, port, {nowhere = {}}), "a sound without a file")
	yes(not pcall(Sounds.new, port, {step = {files = {"step-1", "nowhere"}}}), "one of its files is missing")
	yes(pcall(Sounds.new, port, {nowhere = {length = 1}}), "a length given by hand")
end

-- What is asked for.
do
	local s, d = desk()
	local x = s:play("cart")
	x.volume = .2
	d.run(TICK)
	near(d.loud("cart"), .2, "it is given back at once, and the game's to change")
	x.volume = .4
	d.run(TICK)
	near(d.loud("cart"), .4, "also while it is heard")
	yes(s:state(x) == "heard", "heard")
	s:stop(x)
	yes(s:state(x) == nil, "over")
	local y = s:play("cart")
	s:stop(y)
	d.run(.1)
	yes(#d.all == 1 and s:why("cart") == "called off", "called off before it was heard")
end
do -- a game's own fields disturb nothing, and too loud is loud
	local s, d = desk()
	s:play("hit", {by = "p1", handle = 7, over = true, volume = 3, pan = -2})
	d.run(TICK)
	yes(#s:list() == 1 and d.all[1].first.volume == 1 and d.all[1].first.pan == -1, "kept to what the engine takes")
end
do -- the length is the file's, and the event's where it has one; faster is over sooner
	local s, d = desk()
	local x = s:play("coin", {length = 1})
	d.run(.25)
	x.speed = 2
	d.run(.3)
	yes(s:state(x) == "heard", "not over yet")
	d.run(.12)
	yes(s:state(x) == nil, "over when it has been played")
end
do
	local s, d = desk()
	s:play("blow", {after = .3})
	d.run(.2)
	yes(#d.all == 0, "not yet")
	d.run(.2)
	yes(#d.all == 1, "asked for .3 s later")
end
do
	local s, d = desk({Rules.gap("hit", .1)})
	s:play("hit", {weight = 1})
	s:play("hit", {weight = 2})
	d.run(TICK)
	yes(s:why("hit") == nil and #d.all == 1, "why speaks of the last one asked for")
end

-- Holds: the lowest owner counts, and each moves by itself.
do
	local s, d = desk()
	s:play("a")
	s:hold("heat", "a", 0, .4)
	d.run(.5)
	near(d.loud("a"), 0, "held down in time")
	s:hold("heat", "a", 1, .4)
	d.run(.2)
	near(d.loud("a"), .5, "up again in time, not at once", .1)
	d.run(.25)
	near(d.loud("a"), 1, "there after its fade")
end
do
	local s, d = desk()
	local duck, mute = {}, {}
	s:play("a")
	s:hold(duck, "music", .3, .5)
	s:hold(mute, "music", 0)
	d.run(1)
	s:free(duck)
	s:free(mute)
	d.run(TICK)
	yes(d.loud("a") < .4, "letting go of a mute does not hurry the duck")
	d.run(.6)
	near(d.loud("a"), 1, "all free")
end
do
	local s, d = desk()
	s:hold("me", nil, .5)
	s:play("a")
	s:play("hit")
	d.run(TICK)
	near(d.loud("a"), .5, "everything can be held")
	near(d.loud("hit"), .25, "everything can be held")
end
do
	local s, d = desk()
	s:play("a")
	for _ = 1, 60 do
		s:hold("h", "a", .2, .5)
		s:update(TICK)
	end
	near(d.loud("a"), .2, "the same hold said every tick still arrives")
end
do
	local s, d = desk()
	for _, name in {"a", "hit", "line"} do s:play(name) end
	s:hold("boss", function(x) return x.group ~= "music" and x.name ~= "line" end, .5)
	d.run(TICK)
	near(d.loud("a") + d.loud("line"), 2, "all but some can be held")
	near(d.loud("hit"), .25, "all but some can be held")
	s:free("boss")
	d.run(TICK)
	near(d.loud("hit"), .5, "and let go")
end
do
	local s, d = desk()
	s:play("a")
	s:hold("roar", "music", .6)
	d.run(.1)
	s:hold("line", "music", .3, .3)
	d.run(.1)
	yes(d.loud("a") < .55, "a lower hold over another sets out at once")
end

-- Limits: who goes, and only when the new one is heard.
do
	local s, d = desk({Rules.most("gems", 1), Rules.most(nil, 2)})
	s:play("gem", {weight = 2})
	s:play("coin")
	d.run(.1)
	s:play("gem", {weight = 3})
	d.run(.1)
	yes(#s:list("gems") == 1 and #s:list() == 2, "two limits do not undo each other")
end
do
	local s, d = desk({Rules.most(nil, 1)})
	s:play("coin")
	d.run(.1)
	s:stop(s:list()[1], 1)
	s:play("blow")
	d.run(.05)
	s:play("blow", {weight = 3})
	d.run(.05)
	yes(#s:list() == 1, "a fading sound does not get round the limit")
end
do
	local s, d = desk({Rules.place(nil, here, 20), Rules.most(nil, 2)})
	for i = 9, 1, -1 do s:play("hit", {x = i}) end
	d.run(TICK)
	yes(#d.all == 2 and d.all[1].x.x == 1 and d.all[2].x.x == 2, "the nearest are kept, whatever order they came in")
end
do
	local s, d = desk({Rules.most(nil, 2, true)})
	for _ = 1, 3 do
		s:play("blow")
		d.run(.1)
	end
	yes(d.all[1].stopped and not d.all[2].stopped and d.all[3], "the oldest goes for one just as heavy")
end
do
	local s, d = desk({Rules.most(nil, 1), never("blow")})
	s:play("hit")
	d.run(TICK)
	s:play("blow")
	d.run(TICK)
	yes(#s:list("hit") == 1, "nobody goes for a sound that a later rule refuses")
end
do
	local left
	local s, d = desk({{name = "room", on = "blow", ask = function(_, _, s)
		for _, y in s:list("hit") do s:stop(y) end
		left = #s:list("hit")
	end}})
	s:play("hit")
	d.run(TICK)
	s:play("blow")
	d.run(TICK)
	yes(left == 0 and d.all[1].stopped, "who is leaving is not on the list any more")
end
do
	local s, d = desk(nil, 1)
	s:play("a")
	s:play("b")
	d.run(.1)
	yes(s:why("b") == "the engine has no room" and s:why("a") == nil and #s:list() == 1, "the engine is full, and why says so")
end
do
	local s, d = desk({Rules.place(nil, here, 20), Rules.most(nil, 1)})
	s:play("cart", {x = 20, rise = 1})
	s:play("hit", {volume = .4})
	d.run(TICK)
	yes(d.all[1].x.name == "hit", "a silent loop is not taken for a loud one")
end
do
	local s, d = desk({Rules.most(nil, 1)})
	s.first = function(x, y) return x.name == "hit" and y.name ~= "hit" end
	s:play("blow")
	s:play("hit")
	d.run(TICK)
	yes(d.all[1].x.name == "hit", "a game's own order")
end

-- One song at a time.
do
	local s, d = desk({Rules.song("music", 1.2)})
	s:play("a")
	d.run(TICK)
	near(d.loud("a"), 1, "the first one is there at once")
	d.run(2)
	s:play("b")
	d.run(.6)
	near(d.loud("a"), .5, "one goes", .04)
	near(d.loud("b"), .5, "while the other comes in", .04)
	s:play("c")
	d.run(.1)
	yes(#s:list("music") == 2, "a third in the middle leaves two")
	for _, x in s:list("music") do s:stop(x) end
	d.run(TICK)
	yes(d.loud("a") + d.loud("b") + d.loud("c") == 0, "silence at once")
	s:play("a")
	d.run(1)
	s:play("a")
	d.run(.1)
	yes(#d.of("a") == 2, "the same one goes on")
end
do
	local s, d = desk({Rules.song("music", 1)}, 2)
	s:play("a")
	s:play("cart")
	d.run(.1)
	s:play("b")
	d.run(1.5)
	near(d.loud("a"), 1, "the song goes on when there is no room for the next")
end

-- Rules come and go, and leave nothing behind.
do
	local place = Rules.place(nil, here, 20)
	local s, d = desk({place})
	s:play("cart", {x = 10, pan = -.25})
	d.run(.1)
	near(d.all[1].volume, .25, "half as loud half way")
	near(d.all[1].pan, .5, "from its side")
	s:remove(place)
	d.run(TICK)
	yes(#d.all == 1 and d.all[1].volume == .5 and d.all[1].pan == -.25, "as before without the rule")
end
do
	local s, d = desk({Rules.duck("blow", {"music"}, .3), never("blow")})
	s:play("a")
	s:play("blow")
	d.run(.1)
	near(d.loud("a"), 1, "a refused sound ducks nothing")
end
do
	local s, d = desk()
	s:play("a")
	s:play("blow")
	d.run(.1)
	s:add(Rules.duck("blow", {"music"}, .3))
	d.run(TICK)
	near(d.loud("a"), .3, "a duck added while it is heard")
	d.run(1)
	near(d.loud("a"), 1, "and over with it")
end
do
	local s, d = desk()
	local duck = Rules.duck("blow", {"music"}, .3)
	s:add({name = "off", on = "blow", played = function() s:remove(duck) end})
	s:add(duck)
	s:play("a")
	s:play("blow")
	d.run(.1)
	near(d.loud("a"), 1, "a rule taken off by another is not called any more")
end
do
	local s, d = desk()
	s:add({name = "once", ask = function(rule) s:remove(rule) end})
	s:add(never("hit"))
	s:play("hit")
	d.run(TICK)
	yes(#d.all == 0, "the rule after one that goes is still asked")
end
do
	local s, d = desk()
	local ends = 0
	s:add({name = "chain", on = "hit", ended = function(_, _, s)
		ends += 1
		for _, y in s:list("hit") do s:stop(y) end
	end})
	for _ = 1, 3 do s:play("hit") end
	d.run(1)
	yes(ends == 3, "every sound ends once")
end
do
	local s, d = desk({Rules.mute("a")})
	s:play("a")
	d.run(TICK)
	yes(d.all[1].first.volume == 0, "a muted sound starts silent")
end

-- Pause.
do
	local s, d = desk({Rules.duck("line", {"music"}, .3)})
	s:play("a")
	s:play("line")
	d.run(1)
	local pause = s:add(Rules.pause("hit"))
	d.run(5)
	yes(d.loud("a") + d.loud("line") == 0 and #s:list("line") == 1, "silence, and the line is not used up")
	s:play("blow")
	s:play("hit")
	d.run(TICK)
	yes(#d.of("blow") == 0 and #d.of("hit") == 1 and s:why("blow") == "pause: the game is paused", "only what may")
	s:play("blow")
	s:remove(pause)
	d.run(.5)
	yes(#d.of("blow") == 0, "nor what was asked for in its last tick")
	near(d.loud("line"), 1, "it goes on where it was")
	near(d.loud("a"), .3, "and so does what steps back for it")
	d.run(.6)
	yes(#s:list("line") == 0, "it ends when it should")
end

-- Small ones.
do
	local s, d = desk({Rules.gap("hit", .2, function(x) return x.accent end)})
	s:play("hit")
	d.run(.05)
	s:play("hit", {accent = true})
	s:play("hit")
	d.run(.05)
	yes(#d.all == 2, "the gap never drops an accent")
end
do
	local s, d = desk({Rules.turns("coin")})
	for _ = 1, 3 do
		s:play("coin", {files = {"one", "two"}})
		d.run(TICK)
	end
	yes(d.all[1].x.file == "one" and d.all[2].x.file == "two" and d.all[3].x.file == "one", "one file after the other")
end
do -- a refused sound does not change the next one's pitch, whatever the order of the rules
	local function pitch(first: string): number
		local vary, gap = Rules.vary(nil, .06), Rules.gap(nil, .06)
		local s, d = desk(if first == "vary" then {vary, gap} else {gap, vary})
		for _, wait in {TICK, .1, TICK} do
			s:play("hit")
			d.run(wait)
		end
		return d.all[2].first.speed
	end
	yes(pitch("vary") == pitch("gap"), "the pitch depends on what was heard")
end
do
	local s, d = desk({Rules.place(nil, here, 20), Rules.din(nil, 1, .35)})
	for _ = 1, 20 do s:play("hit", {x = 19}) end
	s:play("hit", {x = 0})
	d.run(TICK)
	near(d.all[1].volume, .5, "far away sounds do not crowd out a near one")
end

-- A game's own rule: a great blow clears the air, also for what was asked for in its own tick.
do
	local till = -1
	local s, d = desk({{
		name = "hush",
		ask = function(_, x, s) if x.weight < 2 and s.now < till then x.volume *= .45 end end,
		played = function(_, x, s) if x.weight >= 2 then till = s.now + .3 end end,
	}})
	s:play("hit")
	s:play("blow")
	d.run(TICK)
	near(d.loud("hit"), .225, "softer after the blow")
end

-- Over the engine's own api: assets by name or by id, categories, and room left for the game.
do
	local calls: any = {live = 0}
	local function begin(id, options)
		calls.live += 1
		calls.id, calls.options = id, options
		return calls.live
	end
	local api = {audio = {
		voice = begin, loop = begin, set = function() end, pause = function() end, resume = function() end,
		stop = function() calls.live -= 1 end,
	}}
	local s = Sounds.open(api, {tap = {}, horn = {file = "sfx://horn", group = "loud"}})
	s:play("tap")
	s:update(TICK)
	yes(calls.id == "audio://tap" and calls.options.category == "sfx", "a name is an asset of audio://")
	s:play("horn")
	s:update(TICK)
	yes(calls.id == "sfx://horn" and calls.options.category == "loud", "an id is taken as it is")
	for _ = 1, 100 do s:play("tap") end
	s:update(TICK)
	yes(calls.live == 60 and s:why("tap") == "the engine has no room", "it leaves the game a few of the engine's 64")
	for _ = 1, 30 do s:update(TICK) end
	yes(calls.live == 0, "every handle is given back")
	yes(not pcall(Sounds.open, api, {drum = {}}), "there is no such sound")
end

-- Two thousand turns of anything in any order: nothing is stopped twice, changed after its end or left over.
do
	local seed = 7
	local function dice(n: number): number
		seed = (seed * 1103515245 + 12345) % 2147483648
		return seed // 65536 % n + 1
	end
	local made: {() -> any} = {
		function() return Rules.gap(nil, .05) end, function() return Rules.most(nil, 3, true) end,
		function() return Rules.most("music", 1) end, function() return Rules.song("music", .3) end,
		function() return Rules.duck("blow", {"music", "hit"}, .3, .1) end, function() return Rules.mute("sfx", .1) end,
		function() return Rules.pause("line") end, function() return Rules.place(nil, here, 20) end,
		function() return Rules.din(nil, 1, .3) end, function() return Rules.vary(nil, .05) end,
	}
	local names = {"hit", "blow", "line", "cart", "a", "b", "c", "gem", "coin"}
	local s, d = desk()
	local rules = {}
	for _ = 1, 2000 do
		local what = dice(12)
		if what <= 6 then
			s:play(names[dice(#names)], {x = if dice(2) == 1 then dice(40) - 20 else nil, weight = dice(3), rise = if dice(4) == 1 then .2 else nil})
		elseif what == 7 then
			local list = s:list(nil, if dice(2) == 1 then "asked" else nil)
			if #list > 0 then s:stop(list[dice(#list)], (dice(3) - 1) / 5) end
		elseif what == 8 and #rules < 6 then
			table.insert(rules, s:add(made[dice(#made)]()))
		elseif what == 9 and #rules > 0 then
			s:remove(table.remove(rules, dice(#rules)))
		end
		s:update(TICK)
		local live = 0
		for _, h in d.all do
			if not h.stopped then
				live += 1
				yes(h.volume >= 0 and h.volume <= 1, "a loudness the engine takes")
			end
		end
		yes(live == #s:list(), "what is heard is what is on the list")
		if #d.all > 400 then
			local kept = {}
			for _, h in d.all do if not h.stopped then table.insert(kept, h) end end
			d.all = kept
		end
	end
	for _, rule in rules do s:remove(rule) end
	for _, x in s:list() do s:stop(x) end
	yes(#s:list() == 0 and next(s.voices) == nil, "nothing is left over")
end
