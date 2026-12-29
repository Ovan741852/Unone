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
	local played, set = {}, {}
	S.start({audio = {
		setCategoryVolume = function() end, stop = function() end, loop = function(id) return id end,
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
