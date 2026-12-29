--!nonstrict
-- Effects over an interface drawn with modules/canvas.luau. Bursts are the engine's particles in the overlay layer (the scene's
-- particle_effects), so they stand above every menu. What has to arrive somewhere, such as coins on their way to a counter, is kept here
-- and drawn with the rest of the screen.
--
--   Bursts.start(api, canvas)   then update(dt) once a tick and draw() last on the page
local Bursts: any = {kept = {}, queue = {}, flying = {}, count = 0, ok = true}
local B = Bursts
local api: any, K: any, V: any

function B.start(host: any, canvas: any) api, K, V = host, canvas, canvas.V end
-- 0..1, the same in every replay.
function B.dice(): number
	B.count += 1
	local v = math.sin(B.count * 78.233) * 43758.5453
	return v - math.floor(v)
end
local function spot(x, y)
	local u = 100 / V.sh
	return {x = (x + V.l) * u, y = (V.h + V.b - y) * u, z = 0}
end
local function begin(name, x, y, o)
	if not B.ok or not api then return nil end
	o = o or {}
	B.count += 1
	local fine, h = pcall(api.particle.play, name, spot(x, y), B.count, {scale = (o.size or 1) * 100 / V.sh, tint = o.tint, rotation = o.turn})
	if fine then return h end
	-- Too many at once is no fault: this one is left out. Anything else would fail every time.
	if not string.find(tostring(h), "PARTICLE_CAPACITY") then B.ok, B.why = false, tostring(h) end
	return nil
end
-- One burst at a place of the canvas. o: size, tint {r=, g=, b=}, turn (radians, anticlockwise), wait (seconds).
function B.play(name, x, y, o)
	if o and o.wait and o.wait > 0 then
		table.insert(B.queue, {t = o.wait, name = name, x = x, y = y, o = {size = o.size, tint = o.tint, turn = o.turn}})
	else
		begin(name, x, y, o)
	end
end
-- One that goes on for as long as somebody asks for it. key: which one it is.
function B.keep(key, name, x, y, o)
	local k = B.kept[key]
	if not k then
		local h = begin(name, x, y, o)
		if not h then return end
		k = {h = h, x = x, y = y}
		B.kept[key] = k
	elseif math.abs(k.x - x) + math.abs(k.y - y) > .05 then
		pcall(api.particle.move, k.h, spot(x, y))
		k.x, k.y = x, y
	end
	k.used = K.t
end
-- A small picture on its way along a bow. o: bend, wait. hit: called when it is there.
function B.fly(icon, x, y, x2, y2, size, life, o)
	if #B.flying >= 26 then return end
	o = o or {}
	local dx, dy = x2 - x, y2 - y
	local bend = o.bend or (B.dice() - .5) * .9
	table.insert(B.flying, {
		icon = icon, x = x, y = y, x2 = x2, y2 = y2, s = size, life = life or .6, t = -(o.wait or 0), hit = o.hit,
		cx = (x + x2) / 2 - dy * bend + (B.dice() - .5) * 14, cy = (y + y2) / 2 + dx * bend + (B.dice() - .5) * 14,
	})
end
function B.update(dt)
	for i = #B.queue, 1, -1 do
		local q = B.queue[i]
		q.t -= dt
		if q.t <= 0 then
			table.remove(B.queue, i)
			begin(q.name, q.x, q.y, q.o)
		end
	end
	for key, k in B.kept do
		if K.t - k.used > .4 then
			pcall(api.particle.finish, k.h)
			B.kept[key] = nil
		end
	end
	for i = #B.flying, 1, -1 do
		local p = B.flying[i]
		p.t += dt
		if p.t >= p.life then
			table.remove(B.flying, i)
			if p.hit then p.hit() end
		end
	end
	if #B.flying > 0 then K.need(.03) end
end
function B.draw()
	if #B.flying == 0 then return end
	local b = K.batch()
	for _, p in B.flying do
		if p.t > 0 then
			local q = p.t / p.life
			local e = q * q * (3 - 2 * q)
			local a, c, d = (1 - e) * (1 - e), 2 * e * (1 - e), e * e
			local s = p.s * (.5 + .9 * math.sin(math.min(1, q * 1.6) * 1.571) - .65 * q)
			K.mid(b, p.icon, a * p.x + c * p.cx + d * p.x2, a * p.y + c * p.cy + d * p.y2, s, math.min(1, (1 - q) * 6))
		end
	end
	K.flush(b)
end
function B.clear()
	for key, k in B.kept do
		pcall(api.particle.stop, k.h)
		B.kept[key] = nil
	end
	B.queue, B.flying = {}, {}
end
return Bursts
