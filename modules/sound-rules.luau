--!nonstrict
-- The rules most games want for `sounds` (docs/sounds.md). Each is one small table, and a game writes its own the same way.
-- `on` is what a rule is about: a sound, a group, a function of the sound, or nil for all of them.
local Rules: any = {}

-- The same sound not again within `gap` seconds; one that `always` says yes to is never dropped, but counts for the next.
function Rules.gap(on: any, gap: number, always: ((x: any) -> boolean)?)
	local last = {}
	return {
		name = "gap", on = on,
		ask = function(_, x, s)
			if s.now - (last[x.name] or -math.huge) < gap - 1e-6 and not (always and always(x)) then return "just heard" end
			return nil
		end,
		played = function(_, x, s) last[x.name] = s.now end,
	}
end

-- At most `most` at once: the lightest goes for a heavier one. With `oldest`, the oldest goes for one that is just as heavy too.
function Rules.most(on: any, most: number, oldest: boolean?)
	return {
		name = "most", on = on,
		ask = function(_, x, s)
			local list = s:list(on)
			if #list < most then return nil end
			local out, light = nil, math.huge
			for _, y in list do
				local weight = if s:state(y) == "going" then -math.huge else y.weight
				if weight < light then out, light = y, weight end
			end
			if not out or light > x.weight or (light == x.weight and not oldest) then return `{most} already` end
			s:stop(out)
			return nil
		end,
	}
end

-- The files of a sound one after the other.
function Rules.turns(on: any)
	local turn = {}
	return {
		name = "turns", on = on,
		ask = function(_, x)
			if x.files then x.file = x.files[(turn[x.name] or 0) % #x.files + 1] end
		end,
		played = function(_, x) turn[x.name] = (turn[x.name] or 0) + 1 end,
	}
end

-- Never quite the same twice, and the same in a replay.
function Rules.vary(on: any, by: number)
	local n = 0
	return {
		name = "vary", on = on,
		ask = function(_, x) x.speed *= 1 + ((n * 37) % 13 - 6) / 6 * by end,
		played = function() n += 1 end,
	}
end

-- One song of a group: the next comes in while the last goes; the same one goes on.
function Rules.song(group: string, fade: number)
	return {
		name = "song", on = group,
		ask = function(_, x, s)
			local list = s:list(group)
			for _, y in list do
				if y.name == x.name and s:state(y) == "heard" then return "is on" end
			end
			for _, y in list do s:stop(y, if s:state(y) == "going" then 0 else fade) end
			if #list > 0 then x.rise = fade end
			return nil
		end,
	}
end

-- While `on` is heard, `others` (a list) step back to `level`.
function Rules.duck(on: any, others: {any}, level: number, fade: number?)
	local function down(rule, s)
		for _, other in others do s:hold(rule, other, level, fade) end
	end
	return {
		name = "duck", on = on,
		added = function(rule, s) if #s:list(on) > 0 then down(rule, s) end end,
		played = function(rule, _, s) down(rule, s) end,
		ended = function(rule, _, s) if #s:list(on) == 0 then s:free(rule) end end,
	}
end

function Rules.mute(on: any, fade: number?)
	return {name = "mute", added = function(rule, s) s:hold(rule, on, 0, fade) end}
end

-- Everything stands still but `but`, and goes on where it was when the rule is taken off. What is asked for meanwhile is never heard.
function Rules.pause(but: any)
	local function still(x)
		return but == nil or not (x.name == but or x.group == but or (type(but) == "function" and but(x)))
	end
	local before = {} -- what was asked for before the pause is only late
	return {
		name = "pause", on = still,
		added = function(_, s) for _, x in s:list(still, "asked") do before[x] = true end end,
		ask = function(_, x) return if before[x] then nil else "the game is paused" end,
		mix = function(_, _, out) out.paused = true end,
		removed = function(_, s)
			for _, x in s:list(still, "asked") do if not before[x] then s:stop(x) end end
		end,
	}
end

-- The more is heard of late, the softer the next: `room` is how much is heard in full, and in `lull` seconds half of it is forgotten.
function Rules.din(on: any, room: number, lull: number)
	local din, at = 0, 0
	local function left(s) return din * .5 ^ ((s.now - at) / lull) end
	return {
		name = "din", on = on,
		ask = function(_, x, s)
			local loud = s:loudness(x)
			if loud > 0 then x.volume *= math.min(1, room / (left(s) + loud)) end
			return if s:loudness(x) < .05 then "lost in the crowd" else nil
		end,
		played = function(_, x, s) din, at = left(s) + s:loudness(x), s.now end,
	}
end

-- Where it is (x, z on the sound): softer with distance, from its side, as it or the listener moves. From `far` on nothing is started;
-- a loop that far away is kept in silence. `ear()` returns the listener's x and z.
function Rules.place(on: any, ear: () -> (number, number), far: number)
	local function near(x)
		local ex, ez = ear()
		local off = math.sqrt((x.x - ex) ^ 2 + ((x.z or 0) - ez) ^ 2)
		return math.max(0, 1 - off / far), math.clamp((x.x - ex) / far, -1, 1)
	end
	return {
		name = "place", on = on,
		ask = function(_, x) return if x.x and not x.loop and near(x) <= 0 then "too far" else nil end,
		mix = function(_, x, out)
			if not x.x then return end
			local by, pan = near(x)
			out.volume *= by
			out.pan = pan
		end,
	}
end
return Rules
