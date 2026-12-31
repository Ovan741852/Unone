--!nonstrict
-- A hand in place of the mouse pointer (docs/ui-cursor.md). It lags behind the way it goes, presses with a squash, springs back, and does
-- something when it is left alone. A finger has no pointer: on a phone nothing is drawn, moved or fetched.
-- All poses stand on one picture, in equal cells, with the wrist at the same place in each.
--
--   local Hand = require("./unone/pointer")
--   Hand.setup({
--       asset = "texture://ui/hand", cell = 256, columns = 4,       -- pixels of a cell, cells in a row; the first cell is 0
--       points = 92, share = 9.5,                                   -- a cell is as tall as 92 points of the page, and at least 9.5 % of the stage
--       wrist = {226, 230},                                         -- it waves around this place of a cell
--       rest = {0, 14, 12}, press = {1, 38, 66},                    -- a cell, and the place in it that touches
--       gestures = {
--           wave = {cells = {2, 3}, beat = .16, times = 4, swing = .2},   -- each cell for `beat` seconds; swing in radians
--           cheer = {cells = {6}, beat = 1, hop = 20},                    -- hop: how high it jumps first, in pixels of a cell
--       },
--       idle = {"wave"}, after = 6, every = 14,                     -- seconds without a move before the first, and between two
--   })
--   Hand.update(api, dt)     -- once a tick
--   Hand.play("cheer")       -- a hand that is busy hops now and does the rest once the mouse is left alone, if that is soon
local Hand = {}
local set: any, moves: any
local min, max, abs, sin, cos = math.min, math.max, math.abs, math.sin, math.cos
local STEP = 1 / 240 -- the springs are followed in steps of this, whatever a tick takes

function Hand.setup(o)
	set = o
	moves = {
		lean = 0, leaning = 0, -- radians around the touching place
		squash = 0, squashing = 0, -- 0 at rest, 1 pressed, below 0 on the way back
		high = 0, rising = 0, -- pixels of a cell
		vx = 0, vy = 0, still = 0, press = 0, held = false, turn = 0, wait = o.after or 6,
	}
end

local function spring(value, speed, goal, stiff, damp)
	speed += (stiff * (goal - value) - damp * speed) * STEP
	return value + speed * STEP, speed
end
local function hop(height)
	-- The speed that carries it so high against the pull below.
	moves.rising = max(moves.rising, math.sqrt(2 * 2600 * height))
end
local function begin(name)
	local g = assert(set.gestures and set.gestures[name], "no gesture " .. tostring(name))
	moves.gesture, moves.time = g, 0
	moves.squashing -= 5
	if g.hop then hop(g.hop) end
end
function Hand.play(name)
	if not moves or moves.finger or moves.refused or not moves.x then return end
	if moves.still > .35 then begin(name) else
		moves.wanted, moves.patience = name, 1.6
		hop(8)
	end
end

-- What the mouse did since the last tick. The rows know a click that came and went within it; a host without them tells what is held.
local function listen(api)
	local m = moves
	local rows = api.input.getPhysicalBatch()
	if not rows then
		local down = api.input.isPointerDown()
		if down and not m.held then m.press = .1 end
		m.held = down
		return
	end
	for _, e in rows.events do
		if e.kind == "viewport" then
			m.lines = e.viewport.css_height
		elseif e.kind == "reset" then
			m.held = false
		elseif e.kind == "pointer" then
			m.finger = e.pointer_type == "touch"
			if e.point then m.lines = e.point.viewport.css_height end
			if e.phase == "down" then m.press, m.held = .1, true elseif e.phase == "up" or e.phase == "cancel" then m.held = false end
		end
	end
end
local function follow(api, dt)
	local m = moves
	local p, aspect = api.input.getScreenPointerPosition(), api.ui.getViewport().aspect
	local x, y = p.x / 100 * aspect, -p.y / 100 -- in heights of the stage, y down
	local dx, dy = x - (m.x or x), y - (m.y or y)
	m.x, m.y = x, y
	local keep = math.exp(-dt / .05)
	m.vx, m.vy = m.vx * keep + dx / dt * (1 - keep), m.vy * keep + dy / dt * (1 - keep)
	if abs(dx) + abs(dy) > .002 or m.held or m.press > 0 then
		m.still, m.wait, m.gesture = 0, set.after or 6, nil
	else
		m.still += dt
	end
	m.press -= dt
end
local function swing(dt)
	local m = moves
	if m.wanted then
		m.patience -= dt
		if m.still > .35 then begin(m.wanted) end
		if m.still > .35 or m.patience <= 0 then m.wanted = nil end
	end
	local g = m.gesture
	if not g then
		if set.idle and m.still > m.wait then
			m.turn = m.turn % #set.idle + 1
			m.wait = m.still + (set.every or 14)
			begin(set.idle[m.turn])
		end
		return set.rest[1], 0
	end
	m.time += dt
	local round = g.beat * #g.cells
	local long = round * (g.times or 1)
	if m.time >= long then
		m.gesture = nil
		m.squashing -= 3
		return set.rest[1], 0
	end
	local ease = min(1, m.time / .12, (long - m.time) / .12)
	return g.cells[(m.time // g.beat) % #g.cells + 1], (g.swing or 0) * ease * sin(m.time / round * 2 * math.pi)
end
local function shake(dt, down)
	local m = moves
	local rest = set.rest
	local wx, wy = set.wrist[1] - rest[2], set.wrist[2] - rest[3]
	local arm = math.sqrt(wx * wx + wy * wy)
	-- The wrist is dragged along behind the finger.
	local drag = max(-.34, min(.34, (wy * m.vx - wx * m.vy) / arm * .11))
	for _ = 1, max(1, math.round(min(dt, .1) / STEP)) do
		m.lean, m.leaning = spring(m.lean, m.leaning, drag, 420, 17)
		m.squash, m.squashing = spring(m.squash, m.squashing, down and 1 or 0, down and 1500 or 620, down and 44 or 15)
		m.high += m.rising * STEP
		m.rising -= 2600 * STEP
		if m.high <= 0 then
			m.high, m.rising = 0, if m.rising < -150 then -m.rising * .42 else 0
		end
	end
end

local function round(value, parts) return math.round(value * parts) / parts end
local told: any
local function show(api, cell, touch, turn, off, size)
	local grow = round(1 - .17 * moves.squash, 200)
	local now = {cell, touch, round(moves.lean + turn, 200), grow, round(off[1], 2), round(off[2] - moves.high, 2), round(size, 20)}
	if told then
		local same = true
		for i, v in now do same = same and v == told[i] end
		if same then return end
	end
	told = now
	local side = set.cell
	-- An App keeps the engine it was built with, and one from before 2026-12-31 refuses these fields: the game goes on without the hand.
	local shown, why = pcall(api.ui.setCursor, {
		kind = "image", asset = set.asset, width = side, height = side, filter = "linear", size = now[7],
		hotspot_x = touch[2], hotspot_y = touch[3], rotation = now[3], scale_x = grow, scale_y = grow, offset_x = now[5], offset_y = now[6],
		source = {x = cell % set.columns * side, y = cell // set.columns * side, width = side, height = side},
	})
	if shown then return end
	if not string.find(tostring(why), "unknown declaration field", 1, true) then error(why, 0) end
	moves.refused = true
end
function Hand.update(api, dt)
	local m = moves
	if m.refused then return end
	listen(api)
	if m.finger then return end
	if dt > 0 then follow(api, dt) end
	local down = m.held or m.press > 0
	local cell, turn = swing(dt)
	shake(dt, down)
	local touch = set.rest
	if down and set.press then cell, touch = set.press[1], set.press end
	-- A wave turns around the wrist: the finger goes, the wrist stays.
	local wx, wy = set.wrist[1] - touch[2], set.wrist[2] - touch[3]
	local off = {wx - (wx * cos(turn) - wy * sin(turn)), wy - (wx * sin(turn) + wy * cos(turn))}
	local size = set.share or 9.5
	if m.lines and m.lines > 0 and set.points then size = max(size, set.points / m.lines * 100) end
	show(api, cell, touch, turn, off, max(.5, min(25, size)))
end
return Hand
