--!nonstrict
-- Draws menus onto one canvas, from pictures on a few sheets, text and panels, and finds what a finger presses.
--
-- The canvas is V.w wide and V.h high, y downwards, the same unit both ways. The shorter side of the screen has V.unit units (100
-- unless the game says otherwise). V.tall: the screen stands upright. The canvas is the part that a phone's notch, rounded corners and
-- home bar leave free. V.l, V.t, V.r, V.b: what lies beyond its edges. V.sw, V.sh: the whole screen. What touches an edge of the canvas
-- and only fills (shades, pictures, bars, places to press) goes on to the edge of the screen: Canvas.reach.
--
--   local K = require("./unone/canvas")
--   K.setup({atlas = require("./atlas"), pages = {"texture://ui/atlas"}, words = require("./unone/words")})
--
-- atlas: {[name] = {x, y, width, height, p = page}}. words: get(s, ...), lang and languages[lang].fonts/.units (modules/words.luau).
-- Buttons, bubbles and lessons use the pictures "glow", "shine", "disc", "white" and "hand" of the atlas, and the stretched parts of
-- `parts`. Every function may be replaced by the game's own; the others then use that one.
local Canvas: any = {
	V = {w = 178, h = 100, unit = 100, tall = false, l = 0, t = 0, r = 0, b = 0, sw = 178, sh = 100},
	t = 0, n = 0, nodes = {}, on = {}, spots = {}, hots = {}, wake = 1, soft = 0,
	CREAM = {1, .97, .90, 1}, GOLD = {1, .84, .16, 1}, DIM = {.80, .75, .84, 1}, INK = {.11, .04, .17, 1},
	SOFT = {.40, .31, .45, 1}, RED = {.89, .07, .20, 1}, GREEN = {.10, .50, .24, 1}, TEAL = {0, .47, .49, 1},
	atlas = {}, pages = {}, font = "sans-serif", screen = "canvas", folder = "texture://ui/",
	-- slices of the stretched pictures in pixels: left, right, top, bottom
	parts = {
		panel = {84, 84, 84, 84}, card = {56, 56, 56, 56}, dark = {68, 68, 68, 68}, red = {74, 74, 60, 82}, teal = {74, 74, 60, 82},
		mustard = {74, 74, 60, 82}, grey = {74, 74, 60, 82}, ribbon = {74, 74, 60, 60},
	},
}
local K, V = Canvas, Canvas.V
local api: any
local max, min, sin = math.max, math.min, math.sin
local function clamp(x: number, a: number, b: number): number return if x < a then a elseif x > b then b else x end
K.clamp = clamp
local STAGE = table.freeze({x = 0, y = 0, width = 100, height = 100})

function K.setup(options: any)
	for k, v in options do K[k] = v end
	if options.words then K.T = options.words.get end
end
function K.start(host: any) api = host end
function K.T(s: string): string return s end
local function language(): any
	local w = K.words
	return w and w.languages[w.lang] or {}
end

-- Easing: how far something is (0..1) after t (0..1) of its time.
function K.out(t)
	t = 1 - clamp(t, 0, 1)
	return 1 - t * t * t
end
function K.back(t)
	t = clamp(t, 0, 1) - 1
	return 1 + 2.7 * t * t * t + 1.7 * t * t
end
function K.spring(t) return if t >= 1 then 1 elseif t <= 0 then 0 else 1 - math.exp(-6 * t) * math.cos(t * 8.5) end

-- When the picture must be drawn again. ease: slow movement, every other picture is enough.
function K.need(t) K.wake = max(K.wake, K.t + t) end
function K.ease(t) K.soft = max(K.soft, K.t + t) end

-- What was on the screen before and is drawn again stays the same table: the engine and the page pass over a frozen node they have seen,
-- so a frame costs what changed in it and not what it shows. Games draw everything every time and need not know.
local before: any = {} -- the nodes of the last frame
local sheets: any, sheet = {}, 0 -- the pictures of each batch of the last frame, by when its first picture came
local SHEETS, NONE = 512, table.freeze({}) -- more batches than any page has are not remembered
local function same(a: any, b: any): boolean
	for k, v in a do
		local w = b[k]
		if v ~= w and not (type(v) == "table" and type(w) == "table" and same(v, w)) then return false end
	end
	for k in b do
		if a[k] == nil then return false end
	end
	return true
end
-- A copy that never changes. A colour in it may be a table the game goes on using.
local function lasting(t: any): any
	local c = table.clone(t)
	for k, v in c do
		if type(v) == "table" and not table.isfrozen(v) then c[k] = lasting(v) end
	end
	return table.freeze(c)
end

-- A frame of the interface: begin, draw, finish.
local grown: any, stack = nil, {} -- grown: {scale, x, y} of what is drawn between K.grow and K.still
function K.begin()
	grown = nil
	stack = {}
	sheet = 0
	K.measure()
	K.nodes, K.n, K.on, K.spots, K.hots = {}, 0, {}, {}, {}
end
function K.finish(node)
	local nodes = K.nodes
	for i, n in nodes do
		local old = before[i]
		if old and (old == n or same(n, old)) then
			-- Frozen when it comes the second time: most of what moves is never seen again.
			nodes[i] = if table.isfrozen(old) then old else lasting(old)
		end
	end
	before = nodes
	K.drawn, K.count = K.t, #nodes
	api.ui.setRoot({kind = "screen", id = K.screen, node = node, children = nodes})
end
function K.measure()
	local v = api.ui.getViewport()
	local s = v.safeBounds
	local fw, fh = s.width / 100, s.height / 100
	local a = v.aspect * fw / fh
	V.a, V.tall, V.rev = v.aspect, v.aspect < 1, v.revision
	if V.tall then
		V.w = max(V.unit, 150 * a)
		V.h = V.w / a
	else
		V.h = max(V.unit, 150 / a)
		V.w = V.h * a
	end
	V.sw, V.sh = V.w / fw, V.h / fh
	V.l, V.t = s.left / 100 * V.sw, s.top / 100 * V.sh
	V.r, V.b = max(0, V.sw - V.w - V.l), max(0, V.sh - V.h - V.t)
end
local function id()
	K.n += 1
	return "n" .. K.n
end
function K.put(node)
	table.insert(K.nodes, node)
	return node
end

-- Everything drawn between K.grow and K.still is k times as large around one point: pages open out of what was pressed, cards jump into place.
function K.grow(cx, cy, k)
	table.insert(stack, grown or false)
	if math.abs(k - 1) < .002 then return end
	local dx, dy = cx * (1 - k), cy * (1 - k)
	grown = if grown then {grown[1] * k, grown[1] * dx + grown[2], grown[1] * dy + grown[3]} else {k, dx, dy}
end
function K.still() grown = table.remove(stack) or nil end
local function scale() return if grown then grown[1] else 1 end
local function placed(x, y, w, h)
	if not grown then return x, y, w, h end
	local k = grown[1]
	return x * k + grown[2], y * k + grown[3], w * k, h * k
end
function K.rect(x, y, w, h)
	x, y, w, h = placed(x, y, w, h)
	local l, r = clamp((x + V.l) / V.sw * 100, 0, 99.98), clamp((x + w + V.l) / V.sw * 100, 0, 100)
	local t, b = clamp(100 - (y + V.t) / V.sh * 100, 0, 100), clamp(100 - (y + h + V.t) / V.sh * 100, 0, 99.98)
	return {x = l, y = b, width = max(.02, r - l), height = max(.02, t - b)}
end
-- A point of the camera's picture (0..1, v upwards) on the canvas, and back.
function K.at(u, v) return u * V.sw - V.l, (1 - v) * V.sh - V.t end
function K.uv(x, y) return (x + V.l) / V.sw, 1 - (y + V.t) / V.sh end
function K.reach(x, y, w, h)
	if grown then return x, y, w, h end
	local x1, y1 = x + w, y + h
	if x <= .01 then x = min(x, -V.l) end
	if y <= .01 then y = min(y, -V.t) end
	if x1 >= V.w - .01 then x1 = max(x1, V.w + V.r) end
	if y1 >= V.h - .01 then y1 = max(y1, V.h + V.b) end
	return x, y, x1 - x, y1 - y
end

-- Pictures of the atlas, many to a node: batch, quad or mid, flush. clip: {left, top, right, bottom}.
function K.batch(clip)
	if not clip then return {quads = {}, c = {-V.l, -V.t, V.w + V.r, V.h + V.b}} end
	local x, y, w, h = placed(clip[1], clip[2], clip[3] - clip[1], clip[4] - clip[2])
	return {quads = {}, c = {max(-V.l, x), max(-V.t, y), min(V.w + V.r, x + w), min(V.h + V.b, y + h)}}
end
local whole: any = {} -- the source of a picture that is not cut, by the picture
local NEAR = {0, 1, -1, 2, -2} -- where the last frame's picture may be when one before it came or went
local function cut(c, s, x, y, w, h)
	local sx, sy, sw, sh = s.x, s.y, s.width, s.height
	if x >= c[1] and y >= c[2] and x + w <= c[3] and y + h <= c[4] then return x, y, w, h, sx, sy, sw, sh end
	local x0, y0, x1, y1 = max(x, c[1]), max(y, c[2]), min(x + w, c[3]), min(y + h, c[4])
	sx, sw = sx + (x0 - x) / w * sw, (x1 - x0) / w * sw
	sy, sh = sy + (y0 - y) / h * sh, (y1 - y0) / h * sh
	-- Rounding: a hair more pixels than the sheet has is refused by the native player.
	if sx + sw > s.x + s.width then sw = s.x + s.width - sx - 1e-6 end
	if sy + sh > s.y + s.height then sh = s.y + s.height - sy - 1e-6 end
	return x0, y0, x1 - x0, y1 - y0, sx, sy, sw, sh
end
function K.quad(b, name, x, y, w, h, op, tint)
	local s, c = K.atlas[name], b.c
	if not s then error("no picture " .. tostring(name)) end
	if op and op <= .01 or w <= 0 or h <= 0 then return end
	x, y, w, h = placed(x, y, w, h)
	if w < .03 or h < .03 or x >= c[3] or y >= c[4] or x + w <= c[1] or y + h <= c[2] then return end
	local sx, sy, sw, sh
	x, y, w, h, sx, sy, sw, sh = cut(c, s, x, y, w, h)
	if w < .02 or h < .02 or sw < .05 or sh < .05 then return end
	local l, t = clamp((x + V.l) / V.sw * 100, 0, 100), min(100, 100 - (y + V.t) / V.sh * 100)
	local bottom = max(0, t - h / V.sh * 100)
	local wide, high = min(w / V.sw * 100, 100 - l), min(h / V.sh * 100, 100 - bottom)
	local asset, seen = K.pages[s.p], if op then clamp(op, 0, 1) else nil
	local quads = b.quads
	if not b.old then
		sheet += 1
		b.old, b.moved = sheets[sheet] or NONE, 0 -- moved: how far the pictures of the last frame lie behind these
		if sheet <= SHEETS then sheets[sheet] = quads end
	end
	local olds, moved = b.old, b.moved
	local at = #quads + 1
	for _, d in NEAR do
		local old = olds[at + moved + d]
		if old and old.asset == asset and old.opacity == seen then
			local r, q, o = old.rect, old.source, old.tint
			if r.x == l and r.y == bottom and r.width == wide and r.height == high
				and q and q.x == sx and q.y == sy and q.width == sw and q.height == sh and not old.transform
				and (if tint then o and o[1] == tint[1] and o[2] == tint[2] and o[3] == tint[3] else not o) then
				quads[at], b.moved = old, moved + d
				return
			end
		end
	end
	local source = whole[s]
	if not source then
		source = table.freeze({x = s.x, y = s.y, width = s.width, height = s.height})
		whole[s] = source
	end
	if sx ~= source.x or sy ~= source.y or sw ~= source.width or sh ~= source.height then
		source = table.freeze({x = sx, y = sy, width = sw, height = sh})
	end
	quads[at] = table.freeze({
		asset = asset, source = source, rect = table.freeze({x = l, y = bottom, width = wide, height = high}),
		opacity = seen, tint = if tint then table.freeze({tint[1], tint[2], tint[3]}) else nil,
	})
end
function K.mid(b, name, x, y, s, op, tint) K.quad(b, name, x - s / 2, y - s / 2, s, s, op, tint) end
-- A long batch becomes several nodes one after the other: what moves costs its neighbours and not all the rest.
-- name: for a batch that is to be found again; the others are numbered.
local MANY = 16
function K.flush(b, named)
	local quads = b.quads
	if #quads == 0 then return end
	local name = named or id()
	for i = 1, #quads, MANY do
		K.put({
			kind = "image_batch", id = if i == 1 then name else `{name}.{i}`, rect = STAGE,
			quads = if #quads <= MANY then quads else table.move(quads, i, min(i + MANY - 1, #quads), 1, {}),
		})
	end
end
-- Full screen: four corners, drawn. color: inside their ink.
function K.corners(b, x, y, s, op, color)
	for _, q in {{.20, K.INK}, {.10, color or K.CREAM}} do
		local t = q[1] * s
		local o = (.20 - q[1]) * s / 2
		local l = s * .40 - o * 2
		for u = 0, 1 do
			for v = 0, 1 do
				K.quad(b, "white", u == 0 and x + o or x + s - o - l, v == 0 and y + o or y + s - o - t, l, t, op, q[2])
				K.quad(b, "white", u == 0 and x + o or x + s - o - t, v == 0 and y + o or y + s - o - l, t, l, op, q[2])
			end
		end
	end
end
function K.icon(name, x, y, s, op, tint)
	local b = K.batch()
	if name == "full" then K.corners(b, x + s * .08, y + s * .08, s * .84, op) else K.quad(b, name, x, y, s, s, op, tint) end
	K.flush(b)
end

-- Text. How wide a line is, in the height of its letters.
function K.wide(s)
	local w = 0
	for _, c in utf8.codes(s) do
		w += if c >= 0x2E80 or c == 215 then 1
			elseif c == 32 then .3
			elseif c == 87 or c == 77 or c == 109 then .98
			elseif c == 119 then .84
			elseif c == 105 or c == 108 or c == 46 or c == 44 or c == 39 or c == 33 or c == 73 then .34
			elseif c >= 65 and c <= 90 then .74
			else .6
	end
	return w
end
-- Where the lines break: by words, or between Chinese signs, but never so that a line starts with a comma or a closing mark.
local shy = {}
for _, c in utf8.codes("，。、！？：；」）》…%") do shy[c] = true end
local function pieces(part) -- {text, width, may not start a line}
	local list, word = {}, ""
	local function done()
		if word ~= "" then table.insert(list, {word, K.wide(word), shy[utf8.codepoint(word)]}) end
		word = ""
	end
	for _, c in utf8.codes(part) do
		local ch = utf8.char(c)
		if c >= 0x2E80 and not (c >= 0xAC00 and c <= 0xD7A3) or c == 8230 then
			done()
			table.insert(list, {ch, K.wide(ch), shy[c]})
		elseif c == 32 then
			done()
			word = " "
		else
			word ..= ch
		end
	end
	done()
	return list
end
function K.flow(s, w, size)
	local out, most = {}, w / size
	for _, part in string.split(s, "\n") do
		local line, x, last, lastw = "", 0, "", 0 -- last: the piece that may still have to move down with what follows
		for _, p in pieces(part) do
			local text, wide, glue = p[1], p[2], p[3]
			if x + wide > most and line ~= "" and not glue then
				table.insert(out, line)
				line, x, text = "", 0, (string.gsub(text, "^ ", ""))
			elseif x + wide > most and glue and #line > #last and #last > 0 then
				table.insert(out, string.sub(line, 1, #line - #last))
				line, x = last, lastw
			end
			line ..= text
			x += wide
			if glue then last, lastw = last .. text, lastw + wide else last, lastw = text, wide end
		end
		table.insert(out, line)
	end
	return #out, table.concat(out, "\n")
end
function K.rows(s, w, size) return (K.flow(s, w, size)) end
local function wrapped(s, w, h, size, left)
	local n, t = K.flow(s, w * .95, size)
	while size > 1.6 and n * size * 1.36 > h + .2 do
		size *= .95
		n, t = K.flow(s, w * .95, size)
	end
	if n == 1 or left then return t, size end
	local k = .95 -- centred lines of about the same length
	while k > .5 do
		local m, q = K.flow(s, w * (k - .04), size)
		if m > n then break end
		t = q
		k -= .04
	end
	return t, size
end
-- o: align start/center/end, wrap, top, thin, shade, op, ink ({x, y}: a second copy of the letters in ink). A line too long is set smaller,
-- so boxes never change. Languages with `fonts` ({bold, thin}) use those faces in place of the game's.
function K.text(x, y, w, h, s, size, color, o)
	o = o or {}
	s = tostring(s)
	if s == "" or size < .35 then return end
	if o.wrap then
		s, size = wrapped(s, w, h, size, o.align)
	else
		size = min(size, w * .99 / max(K.wide(s), 1e-6))
	end
	local u = 100 / V.sh * scale()
	local fonts = language().fonts
	local shadow = o.ink and {offset_x = o.ink[1] * u, offset_y = o.ink[2] * u, color = K.INK}
		or o.shade and {offset_x = 0, offset_y = min(size * .045, .22) * u, color = {.11, .04, .17, .95}} or nil
	K.put({kind = "text", id = id(), text = s, rect = K.rect(x, y, w, h), style = {
		font_family = fonts and fonts[o.thin and 2 or 1] or K.font, font_size = size * u, font_weight = o.thin and 400 or 700,
		line_height = o.wrap and 1.36 or 1.15, color = color or K.CREAM, text_align = o.align or "center",
		vertical_align = o.top and "top" or "middle", wrap = o.wrap and "word" or "none", opacity = o.op, text_shadow = shadow,
	}})
end
-- A name in a small box: on two lines when one would have to be much smaller.
function K.name(x, y, w, h, s, size, color)
	local two = K.wide(s) * size > w * 1.12 and string.find(s, " ")
	K.text(x, y, w, h, s, if two then size * .86 else size, color, if two then {wrap = true} else nil)
end
-- Lettering with a rim of ink all round. Each copy and its shadow are opposite points on one circle, so the rim stays centred while the text
-- is fitted or animated. lite: fewer copies, for small and quick ones.
function K.loud(x, y, w, h, s, size, color, o)
	o = o or {}
	size = min(size, w * .96 / max(K.wide(tostring(s)), 1e-6))
	local r = min(size * .055, .145 + size * .018, .64)
	if not o.align or o.align == "center" then -- a full-width box would clip one side before centring the letters
		local inset = min(w * .01, r)
		x += inset
		w -= 2 * inset
	end
	local d = r * .70710678
	for _, p in if o.lite and size <= 6 then {{r, 0}, {0, r}} else {{r, 0}, {0, r}, {d, d}, {d, -d}} do
		K.text(x - p[1], y - p[2], w, h, s, size, K.INK, {op = o.op, align = o.align, ink = {2 * p[1], 2 * p[2]}})
	end
	K.text(x, y, w, h, s, size, color, {op = o.op, align = o.align})
end
-- A title as it is lettered by hand: every sign on its own, climbing to the right, up and down in turn, one after the other. age: seconds
-- since it came. left: seconds until it goes.
function K.title(x, y, w, h, s, size, color, age, left)
	local signs, all = {}, 0
	for _, c in utf8.codes(s) do
		local wide = K.wide(utf8.char(c)) * 1.02
		table.insert(signs, {utf8.char(c), wide})
		all += wide
	end
	size = min(size, w * .97 / max(all, 1))
	local at, n = x + w / 2 - all * size / 2, #signs
	for i, c in signs do
		local q = K.back(clamp((age - (i - 1) * .028) * 7, 0, 1)) * clamp((left - (n - i) * .022) * 9, 0, 1)
		if c[1] ~= " " and q > .05 then
			local up = (n / 2 - i) * size * .075 * min(1, 8 / n) + (if i % 2 == 0 then -.05 else .05) * size
			K.loud(at - size * .5, y + up, c[2] * size + size, h, c[1], size * (1 + (if i % 2 == 0 then .10 else -.02)) * q, color, {lite = n > 9})
		end
		at += c[2] * size
	end
end
-- Big numbers: 1.23K, 1.2M, or in the steps of ten thousand a language names in `units` ({"萬", "億", ...}).
local STEPS = {"K", "M", "B", "T", "Qa", "Qi", "Sx", "Sp", "Oc", "No", "Dc", "Ud", "Dd", "Td", "Qad", "Qid", "Sxd", "Spd", "Ocd", "Nod", "Vg", "Uvg", "Dvg"}
function K.num(n)
	if n ~= n then return "0" end
	local units = language().units
	local list, base = units or STEPS, if units then 1e4 else 1e3
	if n < base then return if n < 10 and n > 0 and n % 1 > .05 then string.format("%.1f", n) else tostring(math.floor(n + 1e-6)) end
	local k = 0
	while n >= base * .99995 and k < #list do
		n /= base
		k += 1
	end
	if n >= base then return string.format("%.1e", n) .. list[k] end
	local shown = if n >= 100 then string.format("%d", math.floor(n))
		elseif n >= 10 then string.format("%.1f", math.floor(n * 10 + 1e-6) / 10)
		else string.format("%.2f", math.floor(n * 100 + 1e-6) / 100)
	return shown .. list[k]
end

-- Surfaces.
function K.part(name, x, y, w, h, edge, op)
	local s = K.parts[name]
	K.put({
		kind = "image", id = id(), asset = K.folder .. name, rect = K.rect(K.reach(x, y, w, h)), fit = "stretch", style = op and {opacity = op} or nil,
		slice = {left = s[1], right = s[2], top = s[3], bottom = s[4], pixels_per_unit = s[1] / ((edge or 6) * scale() * 100 / V.sh)},
	})
end
function K.picture(name, x, y, w, h, fit, op)
	K.put({kind = "image", id = id(), asset = "texture://" .. name, rect = K.rect(x, y, w, h), fit = fit or "contain", style = op and {opacity = op} or nil})
end
-- A picture that is larger than its place, seen through it. fx, fy (0..1): where the eye rests. pw, ph: its pixels.
function K.view(name, pw, ph, x, y, w, h, fx, fy, op)
	x, y, w, h = K.reach(x, y, w, h)
	local k = min(pw / w, ph / h)
	local sw, sh = min(pw, w * k), min(ph, h * k) -- what the division leaves over must not carry the source past the picture's edge
	K.put({kind = "image_batch", id = id(), rect = STAGE, quads = {{
		asset = "texture://" .. name, rect = K.rect(x, y, w, h), opacity = op,
		source = {x = (pw - sw) * fx, y = (ph - sh) * fy, width = sw, height = sh},
	}}})
end
function K.shade(x, y, w, h, color, radius)
	K.put({kind = "panel", id = id(), rect = K.rect(K.reach(x, y, w, h)), style = {background = color, border_radius = (radius or 0) * scale() * 100 / V.sh}})
end
function K.frame(x, y, w, h, back, line, radius, thick)
	K.put({kind = "panel", id = id(), rect = K.rect(x, y, w, h), style = {
		background = back, border_radius = (radius or 0) * scale() * 100 / V.sh, border_color = line, border_width = (thick or .4) * 100 / V.sh,
	}})
end
function K.bar(x, y, w, h, v, color)
	K.shade(x, y, w, h, {.30, .16, .12, .28}, h / 2)
	v = clamp(v, 0, 1)
	if v > .01 then K.shade(x + .3, y + .3, max(h - .6, (w - .6) * v), h - .6, color or {.90, .28, .18, 1}, (h - .6) / 2) end
end
-- An amount with its picture, centred (o.center) or from the left. Returns the width.
function K.price(x, y, h, icon, s, color, o)
	o = o or {}
	local size = o.size or h * .72
	local w = K.wide(s) * size
	local all = h + w + h * .12
	if o.center then x -= all / 2 end
	K.icon(icon, x, y, h)
	K.text(x + h * 1.10, y - h * .04, w + 2, h, s, size, color or K.INK, {align = "start", shade = o.shade})
	return all
end

-- Places to press. The canvas looks itself what lies under the finger (the last one drawn wins): an input_region of the engine keeps the
-- finger to itself, so nothing could be dragged off it, and a page that changes on the press would lose the release.
function K.hot(name, x, y, w, h, fn)
	if grown then x, y, w, h = placed(x, y, w, h) else x, y, w, h = K.reach(x, y, w, h) end
	K.on[name], K.spots[name] = fn, {x, y, w, h}
	local i = table.find(K.hots, name)
	if i then table.remove(K.hots, i) end
	table.insert(K.hots, name)
end
function K.dead(keep)
	for i = #K.hots, 1, -1 do
		local n = K.hots[i]
		if not (keep and keep(n)) then
			K.on[n] = nil
			table.remove(K.hots, i)
		end
	end
end
function K.held(name) return K.down == name end
function K.block(name)
	K.dead()
	K.hot(name or "nothing", 0, 0, V.w, V.h, function() end)
end
-- o: kind (a part), icon, pic (its share of the height), off, why (what a press on it does while it is off), glow, shine, size, pad, ink, op.
function K.button(name, x, y, w, h, label, fn, o)
	o = o or {}
	local kind = o.off and "grey" or o.kind or "teal"
	local d = K.held(name) and not o.off and .6 or 0
	if o.glow and not o.off then
		local b = K.batch()
		K.quad(b, "glow", x - w * .14, y - h * .6, w * 1.28, h * 2.2, .55 + .35 * sin(K.t * 4), {1, .85, .45})
		K.flush(b)
		K.ease(.1)
	end
	K.part(kind, x, y + d, w, h, h * .514, o.op)
	local q = (K.t + (o.shine or 0) * .17) % 3.2
	if o.shine and not o.off and q < .55 then
		local b = K.batch({x + h * .16, y + d + h * .10, x + w - h * .16, y + d + h * .74})
		K.quad(b, "shine", x - h + (w + h) * q / .55, y + d - h * .05, h, h * .95, .55)
		K.flush(b)
		K.ease(.05)
	end
	local size = o.size or h * .40
	local ic = o.icon and h * (o.pic or .56) or 0
	local gap = ic > 0 and label ~= "" and h * .10 or 0
	local wide = if label ~= "" then K.wide(label) else 0
	if wide > 0 then size = min(size, (w - h * (o.pad or .62) - ic - gap) / wide) end
	local x0 = max(x + (w - wide * size - ic - gap) / 2, x + h * (o.pad and o.pad / 2 or .22))
	if o.icon then K.icon(o.icon, x0, y + d + h * .44 - ic / 2, ic, o.off and .55 or 1) end
	if wide > 0 then
		local color = o.off and {.93, .91, .88, 1} or o.ink or (kind == "mustard" and K.INK or K.CREAM)
		K.text(x0 + ic + gap - .5, y + d - h * .07, min(wide * size, x + w - h * .2 - x0 - ic - gap) + 1, h, label, size, color, {shade = kind ~= "mustard"})
	end
	local does = if o.off then o.why else fn
	if does then K.hot(name, x, y, w, h, does) end
end
-- A round thing to press with only a picture. on: chosen.
function K.round(name, icon, x, y, s, fn, on, op)
	local d = K.held(name) and .5 or 0
	local b = K.batch()
	K.quad(b, "disc", x + s * .04, y + s * .09, s, s, .35, {.10, .03, .03})
	K.quad(b, "disc", x, y + d, s, s, 1, on and {.80, .20, .14} or {.99, .95, .86})
	K.quad(b, "disc", x + s * .06, y + d + s * .06, s * .88, s * .88, 1, on and {.93, .32, .22} or {1, .93, .80})
	K.quad(b, "disc", x + s * .09, y + d + s * .09, s * .82, s * .82, 1, on and {.86, .23, .16} or {1, .97, .90})
	if icon == "full" then
		K.corners(b, x + s * .27, y + d + s * .27, s * .46, op, {.93, .13, .16})
	else
		K.mid(b, icon, x + s / 2, y + d + s / 2, s * .70, op or 1)
	end
	K.flush(b)
	if fn then K.hot(name, x - 1, y - 1, s + 2, s + 2, fn) end
end
-- A bubble with somebody's face. The top or the bottom edge is given. floor: what lies below it stays free, so long words get a wider
-- bubble and it moves up.
function K.tip(line, cx, top, bottom, who, floor)
	local size, fx, tw = 4.5, who and 19 or 0, min(who and 90 or 80, V.w - 4)
	local n, th
	local function fit()
		n = K.rows(line, (tw - fx - 8) * .95, size)
		th = max(who and 17 or 10, n * size * 1.36 + 6)
	end
	fit()
	while floor and top and top + th > floor and n > 1 and tw < min(130, V.w - 4) do
		tw = min(tw + 8, 130, V.w - 4)
		fit()
	end
	local x, y = clamp(cx - tw / 2, 2, V.w - tw - 2), top or bottom - th
	if floor and top then y = min(y, floor - th) end
	K.part("card", x, y, tw, th, 6)
	if who then K.icon(who, x + 1.5, y + th - 19.5, 19) end
	K.text(x + fx + 4, y + .4, tw - fx - 8, th - 1, line, size, K.INK, {wrap = true, align = "start"})
	return th
end
-- A lesson: everything but one place goes dark and dead, and a hand points at it. names: what may still be pressed (or a start of the name).
-- o: dark (0: stays light), up (the hand below, pointing up), who, floor.
function K.lesson(x, y, w, h, line, names, o)
	o = o or {}
	x, y, w, h = x - 1.2, y - 1.2, w + 2.4, h + 2.4
	K.dead(function(n)
		for _, q in names do
			if string.sub(n, 1, #q) == q then return true end
		end
		return false
	end)
	if o.dark ~= 0 then
		local dark = {.10, .03, .04, o.dark or .55}
		local x0, y0, x1, y1 = -V.l, -V.t, V.w + V.r, V.h + V.b
		for _, r in {{x0, y0, V.sw, y - y0}, {x0, y + h, V.sw, y1 - y - h}, {x0, y, x - x0, h}, {x + w, y, x1 - x - w, h}} do
			if r[3] > 0 and r[4] > 0 then K.shade(r[1], r[2], r[3], r[4], dark) end
		end
	end
	local p = .5 + .5 * sin(K.t * 6)
	K.frame(x - p * .5, y - p * .5, w + p, h + p, {0, 0, 0, 0}, {1, .86, .42, 1}, 2, .6)
	local up = o.up == true or o.up == nil and y + h + 30 < V.h
	local hx, hy = x + w / 2, if up then y + h + 1.5 + p * 2 else y - 1.5 - p * 2
	if up then K.icon("hand", hx - 6.5, hy, 13) end
	K.tip(line, clamp(hx, 2, V.w - 2), up and hy + 14 or nil, not up and hy or nil, o.who, o.floor)
	K.need(.05)
end

-- What a finger does. Call it once a tick; it returns what the press runs. K.x, K.y: where it is. K.pressed, K.released: in this tick.
-- K.down: the place it is held on. K.last: the one it left.
function K.pointer()
	local p = api.input.getScreenPointerPosition()
	return K.at(p.x / 100, p.y / 100)
end
-- The rows know every finger: a tap may come and go within one tick, or land while another finger steers. Returns where one landed, and
-- whether the one that counts was lifted.
local lift: boolean?
local function fingers()
	local tap, lifted = nil, lift
	lift = nil
	local rows = api.input.getPhysicalBatch()
	for _, e in if rows then rows.events else {} do
		if e.kind == "pointer" and e.phase == "down" and e.buttons > 0 and e.point and e.route ~= "host_ui" then
			local v = e.point.viewport
			tap = {K.at(e.point.x / v.width, 1 - e.point.y / v.height)}
			K.finger, lift = e.pointer_id, nil
		elseif K.finger and (e.kind == "reset" or e.kind == "pointer" and (e.phase == "up" or e.phase == "cancel") and e.pointer_id == K.finger) then
			if tap then lift = true else lifted = true end
		end
	end
	return tap, lifted
end
local function press()
	K.down, K.sx, K.sy = nil, K.x, K.y
	K.need(.05)
	for i = #K.hots, 1, -1 do
		local name = K.hots[i]
		local r = K.spots[name]
		if K.x >= r[1] and K.x <= r[1] + r[3] and K.y >= r[2] and K.y <= r[2] + r[4] then
			K.down = name
			if K.onPress then K.onPress(name) end
			return K.on[name]
		end
	end
	return nil
end
function K.input()
	local is = api.input.isPointerDown()
	K.x, K.y = K.pointer()
	local tap, lifted = fingers()
	if tap then
		-- Not again what the pointer itself, on a host without rows, has just told.
		K.pressed = K.t - (K.polled or -9) > .1
		K.x, K.y, lifted = tap[1], tap[2], nil
	else
		K.pressed = is and not K.was and K.finger == nil
		if K.pressed then K.polled = K.t end
	end
	local fire = if K.pressed then press() else nil
	if K.finger then
		K.released = lifted == true
		if lifted then K.finger = nil end
	else
		K.released = K.was and not is
	end
	if K.released then
		K.last, K.down = K.down, nil
		K.need(.05)
	end
	K.was = is
	return fire
end
return Canvas
