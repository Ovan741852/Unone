--!nocheck
-- Driver for tests/bindings_golden.rs (read it for what is recorded and why).
-- The harness hands this script a plan module (./plan) listing requests.
-- Ticks alternate: one runs the next request and keeps its rendered outcome,
-- the next publishes that outcome as the "golden" observation; the harness
-- rolls the runtime back after each, so neither leaves anything behind.
-- Editing this file shifts traceback line numbers, so regenerate the goldens
-- with UNONE_GOLDEN=write afterwards (never during the binding refactor).
local Game = {}
local plan = require("./plan")

local api
-- Well-known valid values made in Game.start: a 2D entity's id (transform,
-- rigid body, sprite), a 3D entity's id, and a 16-byte buffer holding 0..15.
local known = {}
-- Proxy reads, proxy writes and callback calls of the current call, in order.
local log = {}

---------------------------------------------------------------------------
-- Deterministic rendering
---------------------------------------------------------------------------
local MAX_ITEMS, MAX_DEPTH, MAX_NODES, MAX_BUFFER = 64, 6, 4000, 256

local function quote(s)
	local valid = utf8.len(s) ~= nil
	local escaped = string.gsub(s, '[%c"\\\128-\255]', function(c)
		if c == "\n" then return "\\n" end
		if c == "\r" then return "\\r" end
		if c == "\t" then return "\\t" end
		if c == '"' then return '\\"' end
		if c == "\\" then return "\\\\" end
		if string.byte(c) >= 128 and valid then return c end
		return string.format("\\x%02x", string.byte(c))
	end)
	return '"' .. escaped .. '"'
end

local function number(n)
	if n ~= n then return "nan" end
	if n == math.huge then return "inf" end
	if n == -math.huge then return "-inf" end
	if n == 0 then return if 1 / n < 0 then "-0" else "0" end
	if n % 1 == 0 and math.abs(n) < 2 ^ 53 then return string.format("%.0f", n) end
	for digits = 1, 17 do
		local text = string.format("%." .. digits .. "g", n)
		if tonumber(text) == n then return text end
	end
	return string.format("%.17g", n)
end

local function identifier(k)
	return type(k) == "string" and string.match(k, "^[%a_][%w_]*$") ~= nil
end

local render

local function renderTable(t, depth, state)
	if state.seen[t] then return "<cycle>" end
	if depth >= MAX_DEPTH then return "{...}" end
	state.seen[t] = true
	local parts, count, index = {}, 0, 1
	local k, v = next(t)
	while k ~= nil do
		count += 1
		if count <= MAX_ITEMS and state.nodes < MAX_NODES then
			state.nodes += 1
			if k == index then
				index += 1
				table.insert(parts, render(v, depth + 1, state))
			else
				index = -1
				local key = if identifier(k) then k else "[" .. render(k, depth + 1, state) .. "]"
				table.insert(parts, key .. "=" .. render(v, depth + 1, state))
			end
		end
		k, v = next(t, k)
	end
	if #parts < count then table.insert(parts, "...+" .. (count - #parts)) end
	state.seen[t] = nil
	local tags = ""
	if getmetatable(t) ~= nil then tags ..= "!meta" end
	if table.isfrozen(t) then tags ..= "!frozen" end
	return "{" .. table.concat(parts, ", ") .. "}" .. tags
end

function render(v, depth, state)
	local kind = typeof(v)
	if v == nil then return "nil" end
	if kind == "boolean" then return tostring(v) end
	if kind == "number" then return number(v) end
	if kind == "string" then return quote(v) end
	if kind == "table" then return renderTable(v, depth or 0, state) end
	if kind == "function" then
		local source = debug.info(v, "s")
		return "<function " .. (if source == "[C]" then "C" else source) .. ">"
	end
	if kind == "buffer" then
		local length = buffer.len(v)
		local bytes = {}
		for i = 0, math.min(length, MAX_BUFFER) - 1 do
			table.insert(bytes, string.format("%02x", buffer.readu8(v, i)))
		end
		return "<buffer " .. length .. " " .. table.concat(bytes) .. (if length > MAX_BUFFER then "..." else "") .. ">"
	end
	if kind == "vector" then
		return "<vector " .. number(v.x) .. " " .. number(v.y) .. " " .. number(v.z) .. ">"
	end
	-- Userdata and threads: only the type, so rendering never runs a
	-- metamethod that could reenter the engine.
	return "<" .. kind .. ">"
end

local function renderValues(packed)
	local state = { seen = {}, nodes = 0 }
	local parts = {}
	for i = 1, packed.n do
		table.insert(parts, render(packed[i], 0, state))
	end
	return "(" .. table.concat(parts, ", ") .. ")"
end

local function keyName(k)
	if type(k) == "string" then return k end
	return "[" .. render(k, 0, { seen = {}, nodes = 0 }) .. "]"
end

---------------------------------------------------------------------------
-- Argument values
---------------------------------------------------------------------------
-- A table that logs every metamethod access. `boom` proxies raise instead.
local function proxy(tag, boom)
	local function note(entry)
		table.insert(log, tag .. entry)
		if boom then error("GOLDEN_PROXY_RAISED at " .. tag .. entry, 0) end
	end
	return setmetatable({}, {
		__index = function(_, k)
			note("." .. keyName(k))
			return nil
		end,
		__newindex = function(t, k, v)
			note("." .. keyName(k) .. "=" .. render(v, 0, { seen = {}, nodes = 0 }))
			rawset(t, k, v)
		end,
		__len = function()
			note(".#")
			return 0
		end,
		__iter = function(t)
			note(".iter")
			return next, t
		end,
	})
end

local function callback(tag)
	return function(...)
		table.insert(log, tag .. renderValues(table.pack(...)))
		return nil
	end
end

local function value(label, slot, self)
	if label == "nil" then return nil end
	if label == "int" then return 3 end
	if label == "float" then return 1.5 end
	if label == "numstr" then return "2" end
	if label == "id" then return known.id end
	if label == "id3" then return known.id3 end
	if label == "true" then return true end
	if label == "empty" then return {} end
	if label == "proxy" then return proxy("p" .. slot) end
	if label == "fn" then return callback("f" .. slot) end
	if label == "buf" then return known.buffer() end
	if label == "boom" then return proxy("boom" .. slot, true) end
	-- The trailing extra argument added after a call that succeeded.
	if label == "extra" then return proxy("x") end
	if label == "self" then return self end
	error("unknown argument label " .. tostring(label))
end

---------------------------------------------------------------------------
-- Hand-written calls. audio, camera and camera3d migrate first, so each of
-- their functions gets valid calls here (the Rust side checks that each has
-- one that succeeds); a few entity and physics calls with option tables are
-- here too, because only a valid table shows the order every field is read
-- in. A case is named "<function path>/<what>" and returns what it wants
-- recorded; a raised error is recorded like any call's.
---------------------------------------------------------------------------
-- A view of a valid table that logs each read (wrapping nested tables the
-- same way), so the order a binding reads fields in is recorded. Raw
-- iteration sees an empty table, as with any proxy.
local function watch(tag, backing)
	return setmetatable({}, {
		__index = function(_, k)
			local name = tag .. "." .. keyName(k)
			table.insert(log, name)
			local v = backing[k]
			if type(v) == "table" then return watch(name, v) end
			return v
		end,
		__len = function()
			table.insert(log, tag .. ".#")
			return #backing
		end,
		__iter = function()
			table.insert(log, tag .. ".iter")
			return next, backing
		end,
	})
end

-- The first line of an error a case caught itself; tracebacks stay with the
-- calls the harness makes.
local function message(err)
	return (string.match(tostring(err), "^[^\n]*"))
end

local cases = {}
local function case(name, run)
	cases[name] = run
end

local function perspective()
	return {
		projection = "perspective",
		position = { x = 1, y = 2, z = 3 },
		target = { x = 0, y = 0, z = 0 },
		fovDegrees = 50,
	}
end

case("audio.play/defaults", function() return api.audio.play("sfx://golden") end)
case("audio.play/options", function()
	return api.audio.play("sfx://golden", { volume = 0.5, speed = 1.25, pan = -0.5, x = 1, y = 2 })
end)
case("audio.play/watched-options", function()
	return api.audio.play("sfx://golden", watch("w", { volume = 0.5, speed = 1.25, pan = -0.5, x = 1, y = 2 }))
end)
case("audio.play/undeclared-category", function() return api.audio.play("sfx://golden", { category = "sfx" }) end)
case("audio.play/entity", function() return api.audio.play("sfx://golden", { entity = known.id }) end)
case("audio.play/unknown-option", function() return api.audio.play("sfx://golden", { loop = true }) end)
case("audio.play/extra-argument", function() return api.audio.play("sfx://golden", nil, proxy("x")) end)
case("audio.loop/defaults", function() return api.audio.loop("bgm://golden") end)
case("audio.loop/options", function() return api.audio.loop("bgm://golden", { volume = 0.25, speed = 0.5 }) end)
case("audio.loop/twice", function() return api.audio.loop("bgm://golden"), api.audio.loop("bgm://golden") end)
case("audio.voice/defaults", function() return api.audio.voice("voice://golden") end)
case("audio.voice/options", function() return api.audio.voice("voice://golden", { volume = 0.75, pan = 0.5 }) end)
case("audio.set/volume", function()
	local handle = api.audio.loop("bgm://golden")
	return handle, api.audio.set(handle, { volume = 0.5, speed = 2, pan = 0.25 })
end)
case("audio.set/watched", function()
	local handle = api.audio.loop("bgm://golden")
	return api.audio.set(handle, watch("w", { volume = 0.5, speed = 2, pan = 0.25, x = 1, y = 2 }))
end)
case("audio.set/position", function()
	local handle = api.audio.loop("bgm://golden")
	return api.audio.set(handle, { x = 3 })
end)
case("audio.set/unknown-field", function()
	local handle = api.audio.loop("bgm://golden")
	return api.audio.set(handle, { gain = 1 })
end)
case("audio.set/extra-argument", function()
	local handle = api.audio.loop("bgm://golden")
	return api.audio.set(handle, { volume = 1 }, proxy("x"))
end)
case("audio.stop/loop", function()
	local handle = api.audio.loop("bgm://golden")
	return api.audio.stop(handle), api.audio.stop(handle)
end)
case("audio.stop/unknown", function() return api.audio.stop("missing") end)
case("audio.stopAll/two", function()
	api.audio.loop("bgm://golden")
	api.audio.voice("voice://golden")
	return api.audio.stopAll()
end)
case("audio.stopAll/none", function() return api.audio.stopAll() end)
case("audio.pause/loop", function()
	local handle = api.audio.loop("bgm://golden")
	return api.audio.pause(handle)
end)
case("audio.pause/unknown", function() return api.audio.pause("missing") end)
case("audio.resume/paused", function()
	local handle = api.audio.loop("bgm://golden")
	api.audio.pause(handle)
	return api.audio.resume(handle)
end)
case("audio.pauseAll/one", function()
	api.audio.loop("bgm://golden")
	return api.audio.pauseAll()
end)
case("audio.resumeAll/one", function()
	api.audio.loop("bgm://golden")
	api.audio.pauseAll()
	return api.audio.resumeAll()
end)
case("audio.setMasterVolume/half", function()
	return api.audio.setMasterVolume(0.5), api.audio.getMasterVolume()
end)
case("audio.setMasterVolume/negative", function() return api.audio.setMasterVolume(-1) end)
case("audio.getMasterVolume/default", function() return api.audio.getMasterVolume() end)
case("audio.setCategoryVolume/music", function()
	return api.audio.setCategoryVolume("music", 0.25), api.audio.getCategoryVolume("music")
end)
case("audio.setCategoryVolume/too-loud", function() return api.audio.setCategoryVolume("music", 2) end)
case("audio.getCategoryVolume/default", function() return api.audio.getCategoryVolume("sfx") end)

case("camera.getPosition/default", function() return api.camera.getPosition() end)
case("camera.setPosition/xy", function()
	return api.camera.setPosition({ x = 4, y = -2 }), api.camera.getPosition()
end)
case("camera.setPosition/watched", function() return api.camera.setPosition(watch("w", { x = 4, y = -2 })) end)
case("camera.setPosition/missing-y", function() return api.camera.setPosition({ x = 4 }) end)
case("camera.setPosition/extra-argument", function() return api.camera.setPosition({ x = 1, y = 1 }, proxy("x")) end)
case("camera.getZoom/default", function() return api.camera.getZoom() end)
case("camera.setZoom/two", function() return api.camera.setZoom(2), api.camera.getZoom() end)
case("camera.setZoom/zero", function() return api.camera.setZoom(0) end)
case("camera.getProjection/default", function() return api.camera.getProjection() end)
case("camera.setProjection/perspective", function()
	return api.camera.setProjection("perspective"), api.camera.getProjection()
end)
case("camera.setProjection/orthographic", function()
	return api.camera.setProjection("orthographic"), api.camera.getProjection()
end)
case("camera.setProjection/unknown", function() return api.camera.setProjection("fisheye") end)
case("camera.getTransform/default", function() return api.camera.getTransform() end)
case("camera.getTransform/perspective", function()
	api.camera.setTransform(perspective())
	return api.camera.getTransform()
end)
case("camera.setTransform/orthographic", function()
	return api.camera.setTransform({ projection = "orthographic", position = { x = 2, y = 3 }, orthographicSize = 7 }),
		api.camera.getTransform()
end)
case("camera.setTransform/perspective", function()
	return api.camera.setTransform({
		projection = "perspective",
		position = { x = 1, y = 2, z = 3 },
		target = { x = 0, y = 0, z = 0 },
		fovDegrees = 50,
		curvature = 0.5,
		handedness = "left",
		rect = { x = 0, y = 0, width = 0.5, height = 1 }, up = { x = 0, y = 0, z = 1 },
	}), api.camera.getTransform()
end)
case("camera.setTransform/watched-orthographic", function()
	return api.camera.setTransform(watch("w", { projection = "orthographic", position = { x = 2, y = 3 }, orthographicSize = 7 }))
end)
case("camera.setTransform/watched-perspective", function()
	return api.camera.setTransform(watch("w", {
		projection = "perspective",
		position = { x = 1, y = 2, z = 3 },
		target = { x = 0, y = 0, z = 0 },
		fovDegrees = 50,
		curvature = 0.5,
		handedness = "right",
	}))
end)
case("camera.setTransform/extra-argument", function()
	return api.camera.setTransform(perspective(), proxy("x"))
end)
-- Partially invalid tables. The perspective branch once switched the
-- projection before it validated handedness and rect; a failed call now
-- leaves the camera unchanged.
case("camera.setTransform/partial-handedness", function()
	local ok, err = pcall(api.camera.setTransform, {
		projection = "perspective",
		position = { x = 1, y = 2, z = 3 },
		target = { x = 0, y = 0, z = 0 },
		curvature = 0.75,
		handedness = "sideways",
	})
	return ok, message(err), api.camera.getTransform()
end)
case("camera.setTransform/partial-rect", function()
	local ok, err = pcall(api.camera.setTransform, {
		projection = "perspective",
		position = { x = 1, y = 2, z = 3 },
		target = { x = 0, y = 0, z = 0 },
		rect = { x = 0 },
	})
	return ok, message(err), api.camera.getTransform()
end)
case("camera.setTransform/partial-fov", function()
	local ok, err = pcall(api.camera.setTransform, {
		projection = "perspective",
		position = { x = 1, y = 2, z = 3 },
		target = { x = 0, y = 0, z = 0 },
		fovDegrees = 200,
	})
	return ok, message(err), api.camera.getTransform()
end)
case("camera.setTransform/orthographic-with-target", function()
	local ok, err = pcall(api.camera.setTransform, {
		projection = "orthographic",
		position = { x = 1, y = 2 },
		target = { x = 0, y = 0, z = 0 },
	})
	return ok, message(err), api.camera.getTransform()
end)
case("camera.setTransform/perspective-without-target", function()
	return api.camera.setTransform({ projection = "perspective", position = { x = 1, y = 2, z = 3 } })
end)
case("camera.setTransform/snake-case", function()
	return api.camera.setTransform({ projection = "orthographic", position = { x = 0, y = 0 }, orthographic_size = 3 })
end)
case("camera3d.getTransform/default", function() return api.camera3d.getTransform() end)
case("camera3d.getTransform/perspective", function()
	api.camera.setTransform(perspective())
	return api.camera3d.getTransform()
end)
case("camera3d.setPosition/xyz", function()
	api.camera.setProjection("perspective")
	return api.camera3d.setPosition({ x = 1, y = 2, z = 3 }), api.camera.getTransform()
end)
case("camera3d.setPosition/watched", function()
	api.camera.setProjection("perspective")
	return api.camera3d.setPosition(watch("w", { x = 1, y = 2, z = 3 }))
end)
case("camera3d.setPosition/orthographic", function() return api.camera3d.setPosition({ x = 1, y = 2, z = 3 }) end)
case("camera3d.setTarget/xyz", function()
	api.camera.setProjection("perspective")
	return api.camera3d.setTarget({ x = 0, y = 1, z = 0 }), api.camera.getTransform()
end)
case("camera3d.setTarget/watched", function()
	api.camera.setProjection("perspective")
	return api.camera3d.setTarget(watch("w", { x = 0, y = 1, z = 0 }))
end)

case("entity.setPosition/watched", function()
	return api.entity.setPosition(known.id, watch("w", { x = 3, y = 4 })), api.entity.getPosition(known.id)
end)
case("entity.setTransform2D/watched", function()
	return api.entity.setTransform2D(known.id, watch("w", { position = { x = 1, y = 2 }, rotation = 0.5, scale = { x = 2, y = 3 } })),
		api.entity.getTransform2D(known.id)
end)
case("entity.setTransform3D/watched", function()
	return api.entity.setTransform3D(known.id3, watch("w", {
		position = { x = 1, y = 2, z = 3 },
		rotation = { x = 0, y = 0.5, z = 0 },
		scale = { x = 1, y = 2, z = 3 },
	})), api.entity.getTransform3D(known.id3)
end)
case("entity.setVelocity/watched", function()
	return api.entity.setVelocity(known.id, watch("w", { x = 1, y = -1 }))
end)
case("physics.applyImpulse/watched", function()
	return api.physics.applyImpulse(known.id, watch("w", { x = 1, y = -1 }))
end)

-- Not in the golden: kept for the separate reentrant test in bindings_golden.rs.
local panicCases = {}
-- camera.setTransform once held the world borrowed mutably while it read
-- `curvature`, so a table whose __index called back into the API there hit
-- a RefCell borrow panic. It now reads the whole table before it borrows,
-- and the call succeeds.
panicCases["camera.setTransform/reentrant-proxy"] = function()
	local transform = setmetatable({
		projection = "perspective",
		position = { x = 1, y = 2, z = 3 },
		target = { x = 0, y = 0, z = 0 },
	}, {
		__index = function(_, k)
			if k == "curvature" then api.camera.getProjection() end
			return nil
		end,
	})
	return api.camera.setTransform(transform)
end

---------------------------------------------------------------------------
-- The API walk (as in api.rs live_api_functions_match_typings_and_catalog)
---------------------------------------------------------------------------
local functions, namespaces, parents = {}, {}, {}

-- Observations carry UTF-8 text; escape anything else.
local function text(s)
	if utf8.len(s) ~= nil then return s end
	return string.sub(quote(s), 2, -2)
end

-- What a call (or a member read) produced, as the "golden" observation
-- carries it: ok, ret | err + errtype, and the log joined by newlines.
local function outcome(ok, ...)
	local result = { ok = ok }
	if ok then
		result.ret = renderValues(table.pack(...))
	else
		local err = ...
		result.err = text(tostring(err))
		result.errtype = typeof(err)
	end
	result.log = table.concat(log, "\n")
	return result
end

local function describeNamespace(path, t)
	local keys = {}
	local k, v = next(t)
	while k ~= nil do
		table.insert(keys, keyName(k) .. ":" .. typeof(v))
		k, v = next(t, k)
	end
	table.clear(log)
	local entry = outcome(pcall(function() return t.goldenUnknownMember end))
	entry.path = path
	entry.keys = table.concat(keys, " ")
	table.insert(namespaces, entry)
end

local function walk(prefix, t, seen)
	if seen[t] then return end
	seen[t] = true
	describeNamespace(if prefix == "" then "api" else "api." .. prefix, t)
	local keys = {}
	for key in t do table.insert(keys, key) end
	table.sort(keys)
	for _, key in keys do
		local child = t[key]
		local path = if prefix == "" then key else prefix .. "." .. key
		-- Engine-internal helpers that games must not call (the live walk
		-- skips them too).
		if string.sub(key, 1, 1) ~= "_" then
			if type(child) == "function" then
				table.insert(functions, path)
				parents[path] = t
			elseif type(child) == "table" then
				walk(path, child, seen)
			end
		end
	end
	seen[t] = nil -- Distinct public paths may share the same table.
end

local function resolve(path)
	local fn = parents[path] and rawget(parents[path], string.match(path, "([^.]+)$"))
	assert(type(fn) == "function", "GOLDEN_HARNESS: no function at " .. path)
	return fn, parents[path]
end

---------------------------------------------------------------------------
-- Running one request
---------------------------------------------------------------------------
local function invoke(request)
	if request.kind == "noop" then return function() end end
	if request.kind == "case" then
		local run = cases[request.name] or panicCases[request.name]
		assert(run, "GOLDEN_HARNESS: no case " .. tostring(request.name))
		return run
	end
	local fn, parent = resolve(request.path)
	local args = {}
	for slot, label in request.args do
		args[slot] = value(label, slot, parent)
	end
	local count = #request.args
	return function() return fn(table.unpack(args, 1, count)) end
end

-- renderItem is a pure view: the UI binding raises its pure-view depth while
-- the host (or virtualList, as here) materializes items.
local function inView(work)
	local result
	api.ui.virtualList({
		id = "golden-view",
		viewport = { left = 0, top = 0, width = 10, height = 10 },
		items = { { key = "only" } },
		key = "key",
		rowHeight = 10,
		renderItem = function()
			result = work()
			return { { kind = "text", id = "golden-item", text = "x", rect = { x = 0, y = 0, width = 1, height = 1 } } }
		end,
	})
	return result
end

local function run(request)
	local work = invoke(request)
	local function attempt()
		table.clear(log)
		return outcome(pcall(work))
	end
	if plan.context == "view" then return inView(attempt) end
	return attempt()
end

function Game.start(engine)
	api = engine
	known.id = api.entity.spawn("golden", {
		transform = { x = 1, y = 2 },
		rigidbody = { radius = 0.5 },
		sprite = { asset = "sprite://golden" },
	})
	known.id3 = api.entity.spawn("golden3d", {
		transform3d = { position = { x = 0, y = 0, z = 0 }, rotation = { x = 0, y = 0, z = 0 }, scale = { x = 1, y = 1, z = 1 } },
	})
	known.buffer = function()
		local b = buffer.create(16)
		for i = 0, 15 do buffer.writeu8(b, i, i) end
		return b
	end
	walk("", api, {})
	table.sort(functions)
	if plan.inventory then
		local caseNames = {}
		for name in cases do table.insert(caseNames, name) end
		table.sort(caseNames)
		api.observation.set("golden_inventory", { functions = functions, namespaces = namespaces, cases = caseNames })
	end
end

local cursor, pending = 1, nil

function Game.update()
	if pending ~= nil then
		api.observation.set("golden", pending)
		pending = nil
		cursor += 1
		return
	end
	local request = plan.requests[cursor]
	if request ~= nil then pending = run(request) end
end

return Game
