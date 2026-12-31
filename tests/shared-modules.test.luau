--!nonstrict
-- The modules an SDK carries for games (docs/shared-modules.md), without an engine around them.
local function same(a: any, b: any, what: string?)
	if a ~= b then error(`{what or "value"}: {tostring(a)} is not {tostring(b)}`, 2) end
end

-- words: only what is spoken is fetched, and the old language stays until the new one is there
do
	local W = require("./unone/words")
	local files: any = {["data://words/languages"] = {{code = "zh-TW"}, {code = "en"}, {code = "ja"}}}
	files["data://words/en"] = {["開始"] = "Start", ["{0} 圈"] = "Lap {0}"}
	files["data://words/ja"] = buffer.fromstring("開始\tスタート\r\n兩行\\n字\tに\\nぎょう\n")
	local there, asked: any = {}, {}
	W.start({
		load = function(id) return assert(files[id], id) end,
		status = function(id) return {state = if there[id] then "ready" else "missing"} end,
		request = function(id) table.insert(asked, id) end,
	})
	same(W.get("開始"), "開始")
	same(W.choose(nil, "zh-Hant-TW"), "zh-TW")
	same(W.choose(nil, "ja-JP"), "ja")
	same(W.choose("en", "ja"), "en", "the player's own choice")
	same(W.choose(nil, "fr"), "en", "a language that is not there")
	same(W.choose(nil, nil), "zh-TW")
	same(W.next(), "en")
	W.turn("en", true)
	same(W.step(), false)
	same(W.step(), false)
	same(#asked, 1, "asked once")
	same(W.get("開始"), "開始", "until the words are there")
	there["data://words/en"] = true
	same(W.step(), true)
	same(W.get("開始"), "Start")
	same(W.get("{0} 圈", 3), "Lap 3")
	same(W.get("沒翻"), "沒翻")
	same(W.missing["沒翻"], true)
	there["data://words/ja"] = true
	W.turn("ja")
	same(W.step(), true)
	same(W.get("兩行\n字"), "に\nぎょう")
	same(W.next(), "zh-TW")
end

-- sound: a gap, a budget, one song
do
	local S = require("./unone/sound")
	local played, set, songs = {}, {}, {}
	S.start({audio = {
		setCategoryVolume = function() end, stop = function(h) set[h] = nil end, loop = function(id, v) set[id], songs[id] = v.volume, v.category return id end,
		play = function(id) table.insert(played, id) end, set = function(h, v) set[h] = v.volume end,
	}}, {gaps = {tap = .5}, songs = {night = .4}})
	S.play("tap")
	S.play("tap")
	same(#played, 1)
	S.update(.6)
	S.play("tap")
	same(#played, 2)
	for i = 1, 20 do S.play("crowd" .. i, .2) end
	assert(#played < 12, "quiet ones step back when it is loud")
	S.play("horn", .9)
	same(played[#played], "audio://horn")
	S.song("night")
	for _ = 1, 200 do S.update(1 / 60) end
	assert(math.abs(set["audio://night"] - .4) < .02, "the song reaches its volume")
	S.over("wild")
	same(set["audio://wild"], .3)
	assert(songs["audio://wild"] ~= songs["audio://night"], "an exclusive category would end the song below")
	for _ = 1, 30 do S.update(1 / 60) end
	assert(set["audio://night"] < .01, "the song below goes on unheard")
	S.over(nil)
	for _ = 1, 10 do S.update(1 / 60) end
	assert(set["audio://wild"] < .3 and set["audio://wild"] > 0, "it fades, it does not break off")
	for _ = 1, 200 do S.update(1 / 60) end
	same(set["audio://wild"], nil)
	assert(math.abs(set["audio://night"] - .4) < .02, "the song below is back")
	S.over("wild")
	S.song("day")
	for _ = 1, 200 do S.update(1 / 60) end
	assert(not set["audio://wild"] and not set["audio://night"] and set["audio://day"] > .29, "a new song ends both")
end

-- canvas: numbers, line breaks, a cut picture, and a tap that comes and goes within one tick
do
	local K = require("./unone/canvas")
	local rows: any, root: any = {}, nil
	K.setup({
		atlas = {white = {x = 10, y = 0, width = 100, height = 50, p = 1}}, pages = {"texture://ui/atlas"},
		words = {lang = "zh-TW", languages = {["zh-TW"] = {units = {"萬", "億"}}}, get = function(s) return s end},
	})
	K.start({
		ui = {
			getViewport = function() return {aspect = 2, revision = 1, safeBounds = {left = 5, top = 0, width = 90, height = 100}} end,
			setRoot = function(r) root = r end,
		},
		input = {
			isPointerDown = function() return false end, getScreenPointerPosition = function() return {x = 0, y = 0} end,
			getPhysicalBatch = function() return {events = rows} end,
		},
	})
	K.begin()
	assert(math.abs(K.V.h - 100) < 1e-6 and math.abs(K.V.w - 180) < 1e-6 and math.abs(K.V.l - 10) < 1e-6)
	same(K.num(9999), "9999")
	same(K.num(12345), "1.23萬")
	same(K.num(3e8), "3.00億")
	same(select(2, K.flow("你好，世界", 2, 1)), "你\n好，\n世界", "a comma never starts a line")
	same(select(2, K.flow("one two", 4, 1)), "one\ntwo")
	local b = K.batch({0, 0, 50, 50})
	K.quad(b, "white", 25, 0, 50, 50)
	same(b.quads[1].source.width, 50, "half of it lies beyond the clip")
	assert(b.quads[1].source.x + b.quads[1].source.width <= 110)
	K.flush(b)
	local pressed = 0
	K.hot("go", 40, 40, 20, 20, function() pressed += 1 end)
	K.finish("page")
	same(#root.children, 1)
	local at = {x = 60, y = 50, viewport = {width = 200, height = 100}}
	rows = {
		{kind = "pointer", phase = "down", buttons = 1, point = at, pointer_id = 7},
		{kind = "pointer", phase = "up", buttons = 0, point = at, pointer_id = 7},
	}
	K.t = 1
	local fire = K.input()
	assert(fire, "the tap counts")
	fire()
	same(pressed, 1)
	same(K.down, "go")
	rows = {}
	K.t = 1.02
	same(K.input(), nil)
	assert(K.released and K.last == "go", "and is over in the tick after")

	-- what does not change stays the same frozen table; what moves takes only its neighbours along
	local colour, shown = {1, 1, 1, 1}, 40
	local function frame(x)
		K.begin()
		local b = K.batch()
		for i = 1, shown do K.quad(b, "white", i, if i == 20 then x else 10, 5, 5, .5, {1, 0, 0}) end
		K.flush(b)
		K.text(0, 0, 50, 10, "one", 5, colour)
		K.finish("page")
		return root.children
	end
	local one, two, three = frame(10), frame(10), frame(10)
	same(#one, 4, "forty pictures are three nodes, and the text")
	same(#one[1].quads + #one[2].quads + #one[3].quads, 40)
	same(one[1].quads[1], three[1].quads[1])
	for i = 1, 4 do
		assert(table.isfrozen(two[i]) and two[i] == three[i], "kept from the second time on")
	end
	local moved = frame(11)
	assert(moved[1] == three[1] and moved[2] ~= three[2] and moved[3] == three[3] and moved[4] == three[4])
	same(moved[2].quads[5], three[2].quads[5], "its neighbours keep their tables")
	frame(11)
	colour[1] = .5
	local other = frame(11)
	assert(not table.isfrozen(colour) and other[4] ~= three[4] and other[4].style.color[1] == .5, "a colour of the game may go on changing")
	shown = 41
	same(#frame(11), 4)
	local ids = {}
	for _, n in root.children do assert(not ids[n.id]) ids[n.id] = true end
	-- one more in front: the others are found one place further on
	K.begin()
	local b = K.batch()
	K.quad(b, "white", 100, 50, 5, 5)
	for i = 1, 41 do K.quad(b, "white", i, if i == 20 then 11 else 10, 5, 5, .5, {1, 0, 0}) end
	K.flush(b)
	same(b.quads[2], other[1].quads[1])
	same(b.quads[42].rect.x, b.quads[41].rect.x + .5)
	K.begin()
	local hud = K.batch()
	for i = 1, 17 do K.quad(hud, "white", i, 10, 5, 5) end
	K.flush(hud, "hud")
	K.finish("page")
	assert(root.children[1].id == "hud" and root.children[2].id == "hud.17", "a batch may be named")
	-- a test may draw for ever without beginning a new page: only so many batches are remembered
	local weak = setmetatable({}, {__mode = "k"})
	K.begin()
	for _ = 1, 2000 do
		local one = K.batch()
		K.quad(one, "white", 10, 10, 5, 5)
		weak[one.quads] = true
	end
	collectgarbage()
	collectgarbage()
	local left = 0
	for _ in weak do left += 1 end
	assert(left <= 513, "batches nobody has any more are let go")
end

-- pulse: a report at the first mark, and no standstill for the time it was put away
do
	local P = require("./unone/pulse")
	local report
	for _ = 1, 14 * 60 do report = P.beat(1 / 60) or report end
	same(report, nil)
	P.beat(3)
	P.away()
	for _ = 1, 2 * 60 do report = P.beat(1 / 60) or report end
	same(report.minute, .25)
	same(report.fps, 60)
	assert(report.stall < 20, "stall " .. report.stall)
end

-- pointer: a hand that lags, presses, springs back, waves when left alone, and stays silent at rest and under a finger
do
	local H = require("./unone/pointer")
	H.setup({
		asset = "texture://hand", cell = 256, columns = 4, points = 90, share = 9.5, wrist = {226, 230}, rest = {0, 14, 12}, press = {1, 38, 66},
		gestures = {wave = {cells = {2, 3}, beat = .16, times = 4, swing = .2}, cheer = {cells = {6}, beat = 1, hop = 20}},
		idle = {"wave"}, after = 6, every = 14,
	})
	local x, y, events: any, shown: any, calls = 50, 50, {}, nil, 0
	local view = {css_height = 720}
	local api: any = {
		input = {
			getScreenPointerPosition = function() return {x = x, y = y} end,
			getPhysicalBatch = function() local now = events; events = {}; return {events = now} end,
		},
		ui = {getViewport = function() return {aspect = 16 / 9} end, setCursor = function(c) shown = c; calls += 1 end},
	}
	local function mouse(phase, kind) table.insert(events, {kind = "pointer", phase = phase, pointer_type = kind or "mouse", point = {viewport = view}}) end
	local function run(seconds, each)
		for _ = 1, math.round(seconds * 60) do
			if each then each() end
			H.update(api, 1 / 60)
		end
	end
	mouse("move")
	run(1)
	same(calls, 1, "a hand at rest is told once")
	same(shown.size, 12.5, "ninety points of 720 lines")
	same(shown.source.x, 0)
	same(shown.hotspot_x, 14)
	run(.15, function() x += 1.5 end)
	assert(shown.rotation > .1, "to the right: the wrist lags to the left, clockwise around the finger; " .. shown.rotation)
	run(.2)
	run(.15, function() x -= 1.5 end)
	assert(shown.rotation < -.05, "to the left " .. shown.rotation)
	run(2)
	same(shown.rotation, 0, "and it hangs still again")
	mouse("down")
	mouse("up")
	run(1 / 60)
	same(shown.source.x, 256, "a click within one tick is seen")
	same(shown.hotspot_x, 38, "with the finger of that pose at the mouse")
	run(.08)
	assert(shown.scale_x < .95, "pressed flat " .. shown.scale_x)
	local largest = 0
	run(.4, function() largest = math.max(largest, shown.scale_x) end)
	same(shown.source.x, 0)
	assert(largest > 1.02, "it springs back past its size " .. largest)
	run(2)
	same(shown.scale_x, 1)
	local before = calls
	run(2)
	same(calls, before, "silent at rest")
	local cells, far: any = {}, 0
	run(3, function()
		cells[shown.source.x .. "," .. shown.source.y] = true
		-- The wrist stays where it is, whatever the hand does.
		local a, wx, wy = shown.rotation, 226 - 14, 230 - 12
		local dx, dy = wx * math.cos(a) - wy * math.sin(a) + shown.offset_x - wx, wx * math.sin(a) + wy * math.cos(a) + shown.offset_y - wy
		if shown.scale_x == 1 then far = math.max(far, math.abs(dx) + math.abs(dy)) end
	end)
	assert(cells["512,0"] and cells["768,0"], "it waves")
	assert(far < 2, "around the wrist " .. far)
	same(shown.source.x, 0)
	run(.5, function() x += .5 end)
	H.play("cheer")
	run(.1)
	same(shown.source.y, 0, "a hand that has just moved keeps pointing")
	assert(shown.offset_y < -2, "but hops " .. shown.offset_y)
	run(.5)
	same(shown.source.y, 256, "and cheers once it is left alone")
	run(2)
	H.play("cheer")
	run(2, function() x += .5 end)
	run(1)
	same(shown.source.y, 0, "too late to cheer")
	H.play("cheer")
	local highest = 0
	run(.5, function() highest = math.min(highest, shown.offset_y) end)
	same(shown.source.y, 256)
	assert(highest < -17 and highest > -23, "it jumps as high as it was told " .. highest)
	run(3)
	before = calls
	mouse("down", "touch")
	run(9)
	same(calls, before, "a finger has no pointer")
	-- An App with an older engine: asked once, and never again. Any other refusal is the game's own fault and is heard.
	local asked, words = 0, "UI_CURSOR_INVALID: unknown declaration field"
	api.ui.setCursor = function() asked += 1; error(words, 0) end
	local set = {asset = "texture://hand", cell = 256, columns = 4, wrist = {226, 230}, rest = {0, 14, 12}, gestures = {wave = {cells = {2, 3}, beat = .16, times = 4, swing = .2}}, idle = {"wave"}, after = 6, every = 14}
	H.setup(set)
	mouse("move")
	run(20, function() x += .1 end)
	H.play("wave")
	same(asked, 1, "the game goes on without the hand")
	words = "UI_CURSOR_INVALID: image, positive finite dimensions, or hotspot"
	H.setup(set)
	assert(not pcall(run, 1, function() x += .5 end), "a wrong declaration still stops")
end
