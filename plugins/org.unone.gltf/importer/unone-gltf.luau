--!strict
-- glTF 2.0 binary (.glb) importer for the Unone import pipeline
-- (docs/import-pipeline.md). Nodes, registered in project.unone.json as
-- {"module": "import/unone-gltf.luau", "node": "<node>"}:
--   mesh   the default scene flattened into one static mesh, node transforms
--          applied, with the first textured material's base colour image
--   moving the same scene with its skins and animations baked for
--          unone-moving.luau: vertices with joints, and every clip's joint
--          matrices sampled at a fixed rate
--   image  one of the file's images, as it is
-- UVs flip to the engine's convention (v = 0 at the bottom). Draco, meshopt
-- and KTX2 compression, sparse accessors, external buffers and images, and
-- morph targets are not read: export without them.

type Json = any

local function fail(message: string): never
	error("GLTF_IMPORT_FAILED: " .. message, 0)
end

-- A small JSON reader: the import VM has no JSON decoder.
local function parseJson(text: string): Json
	local at = 1
	local function skip()
		at = string.find(text, "[^ \t\r\n]", at) or (#text + 1)
	end
	local escapes = { b = "\b", f = "\f", n = "\n", r = "\r", t = "\t" }
	local function parseString(): string
		at += 1
		local parts = {}
		while true do
			local stop = string.find(text, '["\\]', at)
			if not stop then
				fail("unterminated JSON string")
			end
			table.insert(parts, string.sub(text, at, stop - 1))
			if string.sub(text, stop, stop) == '"' then
				at = stop + 1
				return table.concat(parts)
			end
			local escape = string.sub(text, stop + 1, stop + 1)
			if escape == "u" then
				local code = tonumber(string.sub(text, stop + 2, stop + 5), 16) or fail("bad \\u escape")
				table.insert(parts, utf8.char(code))
				at = stop + 6
			else
				table.insert(parts, escapes[escape] or escape)
				at = stop + 2
			end
		end
	end
	local parseValue: () -> Json
	function parseValue(): Json
		skip()
		local c = string.sub(text, at, at)
		if c == "{" then
			at += 1
			local object = {}
			skip()
			if string.sub(text, at, at) == "}" then
				at += 1
				return object
			end
			while true do
				skip()
				if string.sub(text, at, at) ~= '"' then
					fail("expected a JSON key")
				end
				local key = parseString()
				skip()
				if string.sub(text, at, at) ~= ":" then
					fail("expected ':' in JSON")
				end
				at += 1
				object[key] = parseValue()
				skip()
				local d = string.sub(text, at, at)
				at += 1
				if d == "}" then
					return object
				elseif d ~= "," then
					fail("expected ',' or '}' in JSON")
				end
			end
		elseif c == "[" then
			at += 1
			local array = {}
			skip()
			if string.sub(text, at, at) == "]" then
				at += 1
				return array
			end
			while true do
				table.insert(array, parseValue())
				skip()
				local d = string.sub(text, at, at)
				at += 1
				if d == "]" then
					return array
				elseif d ~= "," then
					fail("expected ',' or ']' in JSON")
				end
			end
		elseif c == '"' then
			return parseString()
		elseif string.sub(text, at, at + 3) == "true" then
			at += 4
			return true
		elseif string.sub(text, at, at + 4) == "false" then
			at += 5
			return false
		elseif string.sub(text, at, at + 3) == "null" then
			at += 4
			return nil
		end
		local first, last = string.find(text, "^-?%d+%.?%d*[eE]?[-+]?%d*", at)
		if not first then
			fail("bad JSON value at byte " .. at)
		end
		at = (last :: number) + 1
		return tonumber(string.sub(text, first, last))
	end
	return parseValue()
end

local COMPONENTS = { SCALAR = 1, VEC2 = 2, VEC3 = 3, VEC4 = 4, MAT4 = 16 }
local SIZES = { [5120] = 1, [5121] = 1, [5122] = 2, [5123] = 2, [5125] = 4, [5126] = 4 }
local READERS = {
	[5120] = buffer.readi8,
	[5121] = buffer.readu8,
	[5122] = buffer.readi16,
	[5123] = buffer.readu16,
	[5125] = buffer.readu32,
	[5126] = buffer.readf32,
}
local NORMALIZE = { [5120] = 1 / 127, [5121] = 1 / 255, [5122] = 1 / 32767, [5123] = 1 / 65535 }
local UNSUPPORTED = {
	KHR_draco_mesh_compression = "Draco compression",
	EXT_meshopt_compression = "meshopt compression",
	KHR_texture_basisu = "KTX2/Basis textures",
}
-- Read by every node: small vertex types, and WebP images beside PNG and JPEG.
local READ = { KHR_mesh_quantization = true, EXT_texture_webp = true }
local IMAGES = { ["image/png"] = true, ["image/jpeg"] = true, ["image/webp"] = true }
-- A 1x1 white PNG for models without a base colour texture.
local WHITE_PNG = "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000d49444154789c63f8ffffff7f0009fb03fd2a86e38a0000000049454e44ae426082"

local function fromHex(hex: string): buffer
	local bytes = buffer.create(#hex // 2)
	for i = 0, #hex // 2 - 1 do
		buffer.writeu8(bytes, i, tonumber(string.sub(hex, i * 2 + 1, i * 2 + 2), 16) :: number)
	end
	return bytes
end

local function compose(t: { number }, r: { number }, s: { number }): { number }
	local x, y, z, w = r[1], r[2], r[3], r[4]
	local xx, yy, zz = x * x, y * y, z * z
	local xy, xz, yz, wx, wy, wz = x * y, x * z, y * z, w * x, w * y, w * z
	return {
		(1 - 2 * (yy + zz)) * s[1], 2 * (xy + wz) * s[1], 2 * (xz - wy) * s[1], 0,
		2 * (xy - wz) * s[2], (1 - 2 * (xx + zz)) * s[2], 2 * (yz + wx) * s[2], 0,
		2 * (xz + wy) * s[3], 2 * (yz - wx) * s[3], (1 - 2 * (xx + yy)) * s[3], 0,
		t[1], t[2], t[3], 1,
	}
end

local function multiply(a: { number }, b: { number }): { number }
	local m = table.create(16, 0)
	for column = 0, 3 do
		for row = 0, 3 do
			local sum = 0
			for k = 0, 3 do
				sum += a[k * 4 + row + 1] * b[column * 4 + k + 1]
			end
			m[column * 4 + row + 1] = sum
		end
	end
	return m
end

local IDENTITY = { 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1 }

type Model = {
	gltf: Json,
	-- The values of an accessor one after another, and how many each item has.
	accessor: (index: number) -> ({ number }, number),
	image: (index: number) -> buffer,
	-- The image a material's base colour reads, if any.
	pictureOf: (material: number?) -> number?,
}

local function open(glb: buffer): Model
	if buffer.len(glb) < 20 or buffer.readu32(glb, 0) ~= 0x46546C67 then
		fail("not a binary glTF (.glb); export the model as GLB")
	end
	if buffer.readu32(glb, 4) ~= 2 then
		fail("only glTF 2.0 is supported")
	end
	local jsonLength = buffer.readu32(glb, 12)
	if buffer.readu32(glb, 16) ~= 0x4E4F534A then
		fail("the first GLB chunk must be JSON")
	end
	local gltf = parseJson(buffer.readstring(glb, 20, jsonLength))
	local binOffset = 20 + jsonLength
	local binStart = binOffset + 8
	if binOffset + 8 > buffer.len(glb) or buffer.readu32(glb, binOffset + 4) ~= 0x004E4942 then
		fail("the GLB has no binary chunk")
	end
	for _, name in gltf.extensionsRequired or {} do
		if not READ[name] then
			fail(`{UNSUPPORTED[name] or name} ({name}) is not supported; export without it`)
		end
	end

	local function accessor(index: number): ({ number }, number)
		local a = (gltf.accessors or {})[index + 1] or fail(`accessor {index} does not exist`)
		if a.sparse then
			fail("sparse accessors are not supported")
		end
		local view = gltf.bufferViews[a.bufferView + 1] or fail(`buffer view {a.bufferView} does not exist`)
		if (view.buffer or 0) ~= 0 then
			fail("only the GLB's own binary buffer is supported")
		end
		local width = COMPONENTS[a.type] or fail(`accessor type {a.type}`)
		local size = SIZES[a.componentType] or fail(`component type {a.componentType}`)
		local read = READERS[a.componentType]
		local stride = view.byteStride or width * size
		local base = binStart + (view.byteOffset or 0) + (a.byteOffset or 0)
		local factor = if a.normalized then NORMALIZE[a.componentType] or 1 else 1
		local values = table.create(a.count * width)
		for item = 0, a.count - 1 do
			for c = 0, width - 1 do
				values[item * width + c + 1] = read(glb, base + item * stride + c * size) * factor
			end
		end
		return values, width
	end

	local function image(index: number): buffer
		local source = (gltf.images or {})[index + 1] or fail(`image {index} does not exist`)
		if source.uri then
			fail("external images are not supported; pack textures into the GLB")
		end
		if not IMAGES[source.mimeType] then
			fail(`texture type {source.mimeType} is not supported (PNG, JPEG or WebP)`)
		end
		local view = gltf.bufferViews[source.bufferView + 1]
		local bytes = buffer.create(view.byteLength)
		buffer.copy(bytes, 0, glb, binStart + (view.byteOffset or 0), view.byteLength)
		return bytes
	end

	local function pictureOf(index: number?): number?
		local material = index and (gltf.materials or {})[index + 1]
		local info = material and material.pbrMetallicRoughness and material.pbrMetallicRoughness.baseColorTexture
		local texture = info and gltf.textures[info.index + 1]
		if not texture then
			return nil
		end
		local webp = texture.extensions and texture.extensions.EXT_texture_webp
		return if webp then webp.source else texture.source
	end

	return { gltf = gltf, accessor = accessor, image = image, pictureOf = pictureOf }
end

local function sceneNodes(gltf: Json): { number }
	local scene = (gltf.scenes or {})[(gltf.scene or 0) + 1] or fail("the GLB has no scene")
	return scene.nodes or {}
end

-- One animated property of a node, read at any second.
type Track = { node: number, path: string, times: { number }, values: { number }, width: number, mode: string }

local function slerp(a: { number }, b: { number }, t: number): { number }
	local dot = a[1] * b[1] + a[2] * b[2] + a[3] * b[3] + a[4] * b[4]
	local sign = if dot < 0 then -1 else 1
	dot = math.abs(dot)
	local u, v = 1 - t, t
	if dot < 0.9995 then
		local angle = math.acos(dot)
		u, v = math.sin(u * angle) / math.sin(angle), math.sin(v * angle) / math.sin(angle)
	end
	return { a[1] * u + b[1] * v * sign, a[2] * u + b[2] * v * sign, a[3] * u + b[3] * v * sign, a[4] * u + b[4] * v * sign }
end

local function normalized(q: { number }): { number }
	local length = math.sqrt(q[1] * q[1] + q[2] * q[2] + q[3] * q[3] + q[4] * q[4])
	return if length == 0 then { 0, 0, 0, 1 } else { q[1] / length, q[2] / length, q[3] / length, q[4] / length }
end

-- A cubic spline stores an in-tangent, a value and an out-tangent per key.
local function sample(track: Track, second: number): { number }
	local times, width = track.times, track.width
	local cubic = track.mode == "CUBICSPLINE"
	local function item(key: number, part: number): { number }
		local at = if cubic then ((key - 1) * 3 + part) * width else (key - 1) * width
		return table.move(track.values, at + 1, at + width, 1, table.create(width))
	end
	local last = #times
	if second <= times[1] or last == 1 then
		return item(1, 1)
	elseif second >= times[last] then
		return item(last, 1)
	end
	local key = 1
	while times[key + 1] <= second do
		key += 1
	end
	if track.mode == "STEP" then
		return item(key, 1)
	end
	local span = times[key + 1] - times[key]
	local t = (second - times[key]) / span
	local a, b = item(key, 1), item(key + 1, 1)
	if cubic then
		local leave, arrive = item(key, 2), item(key + 1, 0)
		local t2, t3 = t * t, t * t * t
		local out = table.create(width)
		for c = 1, width do
			out[c] = (2 * t3 - 3 * t2 + 1) * a[c] + (t3 - 2 * t2 + t) * span * leave[c] + (3 * t2 - 2 * t3) * b[c] + (t3 - t2) * span * arrive[c]
		end
		return if width == 4 then normalized(out) else out
	elseif width == 4 then
		return normalized(slerp(a, b, t))
	end
	local out = table.create(width)
	for c = 1, width do
		out[c] = a[c] + (b[c] - a[c]) * t
	end
	return out
end

local PROPERTIES = { translation = true, rotation = true, scale = true }
type Clip = { name: string, seconds: number, tracks: { Track } }

local function readClips(model: Model, only: { string }?): { Clip }
	local clips: { Clip } = {}
	for index, animation in model.gltf.animations or {} do
		local name = animation.name or `clip {index}`
		if not only or table.find(only, name) then
			local tracks: { Track }, seconds = {}, 0
			for _, channel in animation.channels do
				local target = channel.target
				if target.node and PROPERTIES[target.path] then
					local sampler = animation.samplers[channel.sampler + 1]
					local times = model.accessor(sampler.input)
					local values, width = model.accessor(sampler.output)
					seconds = math.max(seconds, times[#times])
					table.insert(tracks, { node = target.node, path = target.path, times = times, values = values, width = width, mode = sampler.interpolation or "LINEAR" })
				end
			end
			table.insert(clips, { name = name, seconds = seconds, tracks = tracks })
		end
	end
	if only and #clips ~= #only then
		fail("params.clips names a clip the file does not have")
	end
	return if #clips > 0 then clips else { { name = "rest", seconds = 0, tracks = {} } }
end

-- What moves vertices: a skin's joints, each with its inverse bind matrix, or a
-- mesh node that no skin holds, such as a weapon in a hand.
type Mover = { node: number, inverse: { number }? }
type Part = { material: number?, picture: number?, color: { number }, vertices: { buffer }, indices: { number }, count: number }

local STRIDE = 80
local function readMovers(model: Model): ({ Mover }, { number }, (node: number) -> number)
	local movers: { Mover }, firstOfSkin: { number } = {}, {}
	for s, skin in model.gltf.skins or {} do
		firstOfSkin[s] = #movers
		local inverse = if skin.inverseBindMatrices then model.accessor(skin.inverseBindMatrices) else nil
		for j, node in skin.joints do
			table.insert(movers, { node = node, inverse = if inverse then table.move(inverse, j * 16 - 15, j * 16, 1, {}) else nil })
		end
	end
	local held: { [number]: number } = {}
	return movers, firstOfSkin, function(node: number): number
		if not held[node] then
			table.insert(movers, { node = node, inverse = nil })
			held[node] = #movers - 1
		end
		return held[node]
	end
end

-- One primitive's vertices: position, uv, colour, then joints, weights and
-- facing, the attributes of the material unone-moving.luau uses.
local function vertexBytes(model: Model, primitive: Json, first: number, still: number?, color: { number }): buffer
	local attributes = primitive.attributes
	local function read(name: string): ({ number }?, number)
		if attributes[name] then
			return model.accessor(attributes[name])
		end
		return nil, 0
	end
	local points = read("POSITION") or fail("a primitive has no POSITION")
	local coords, normals, joints, weights = read("TEXCOORD_0"), read("NORMAL"), read("JOINTS_0"), read("WEIGHTS_0")
	local count = #points // 3
	local bytes = buffer.create(count * STRIDE)
	for v = 0, count - 1 do
		local at = v * STRIDE
		local function put(index: number, value: number)
			buffer.writef32(bytes, at + index * 4, value)
		end
		for c = 0, 2 do
			put(c, points[v * 3 + c + 1])
			put(17 + c, if normals then normals[v * 3 + c + 1] else if c == 1 then 1 else 0)
		end
		put(3, if coords then coords[v * 2 + 1] else 0)
		put(4, if coords then 1 - coords[v * 2 + 2] else 0)
		for c = 0, 3 do
			put(5 + c, color[c + 1])
		end
		local sum = 0
		if not still and joints and weights then
			for c = 1, 4 do
				sum += weights[v * 4 + c]
			end
		end
		for c = 0, 3 do
			put(9 + c, if sum > 0 then first + (joints :: any)[v * 4 + c + 1] else still or first)
			put(13 + c, if sum > 0 then (weights :: any)[v * 4 + c + 1] / sum else if c == 0 then 1 else 0)
		end
	end
	return bytes
end

local function readParts(model: Model, firstOfSkin: { number }, holdNode: (node: number) -> number): { Part }
	local gltf = model.gltf
	local parts: { Part }, byMaterial = {}, {}
	local function visit(index: number)
		local node = gltf.nodes[index + 1] or fail(`node {index} does not exist`)
		for _, primitive in if node.mesh then gltf.meshes[node.mesh + 1].primitives else {} do
			if (primitive.mode or 4) ~= 4 then
				fail("only triangle primitives are supported")
			end
			local key = primitive.material or -1
			local part: Part = byMaterial[key]
			if not part then
				local material = primitive.material and gltf.materials[primitive.material + 1]
				local color = material and material.pbrMetallicRoughness and material.pbrMetallicRoughness.baseColorFactor
				part = { material = primitive.material, picture = model.pictureOf(primitive.material), color = color or { 1, 1, 1, 1 }, vertices = {}, indices = {}, count = 0 }
				byMaterial[key] = part
				table.insert(parts, part)
			end
			local skinned = node.skin and primitive.attributes.JOINTS_0
			local bytes = vertexBytes(model, primitive, if skinned then firstOfSkin[node.skin + 1] else 0, if skinned then nil else holdNode(index), part.color)
			local count = buffer.len(bytes) // STRIDE
			local list = if primitive.indices then model.accessor(primitive.indices) else nil
			for i = 1, if list then #list else count do
				table.insert(part.indices, part.count + if list then list[i] else i - 1)
			end
			table.insert(part.vertices, bytes)
			part.count += count
		end
		for _, child in node.children or {} do
			visit(child)
		end
	end
	for _, root in sceneNodes(gltf) do
		visit(root)
	end
	return if #parts > 0 then parts else fail("the default scene has no triangles")
end

-- Every mover's 3x4 matrix (three rows of four floats) at one second of a clip.
local function writePose(model: Model, clip: Clip, second: number, movers: { Mover }, scale: number, out: buffer, offset: number)
	local nodes = model.gltf.nodes
	local posed: { [number]: { [string]: { number } } } = {}
	for _, track in clip.tracks do
		posed[track.node] = posed[track.node] or {}
		posed[track.node][track.path] = sample(track, second)
	end
	local world: { [number]: { number } } = {}
	local function visit(index: number, parent: { number })
		local node, now = nodes[index + 1], posed[index] or {}
		local own = if node.matrix and not posed[index]
			then node.matrix
			else compose(
				now.translation or node.translation or { 0, 0, 0 },
				now.rotation or node.rotation or { 0, 0, 0, 1 },
				now.scale or node.scale or { 1, 1, 1 }
			)
		world[index] = multiply(parent, own)
		for _, child in node.children or {} do
			visit(child, world[index])
		end
	end
	for _, root in sceneNodes(model.gltf) do
		visit(root, IDENTITY)
	end
	for m, mover in movers do
		local matrix = world[mover.node] or fail(`node {mover.node} moves vertices but is not in the default scene`)
		if mover.inverse then
			matrix = multiply(matrix, mover.inverse)
		end
		for row = 0, 2 do
			for column = 0, 3 do
				buffer.writef32(out, offset + ((m - 1) * 12 + row * 4 + column) * 4, matrix[column * 4 + row + 1] * scale)
			end
		end
	end
end

local MAX_SIDE = 4096
local function bakeClips(model: Model, movers: { Mover }, params: Json): (buffer, Json, number)
	local fps, scale = params.fps or 30, params.scale or 1
	local clips = readClips(model, params.clips)
	local rows, info = 0, {}
	for _, clip in clips do
		local frames = math.max(1, math.ceil(clip.seconds * fps - 0.001) + 1)
		info[clip.name] = { first = rows, frames = frames, seconds = clip.seconds }
		rows += frames
	end
	if rows > MAX_SIDE or #movers * 3 > MAX_SIDE then
		fail(`{rows} poses of {#movers} joints; at most {MAX_SIDE} poses and {MAX_SIDE // 3} joints: lower params.fps or name fewer params.clips`)
	end
	local width = #movers * 48
	local poses = buffer.create(rows * width)
	for _, clip in clips do
		local at = info[clip.name]
		for frame = 0, at.frames - 1 do
			-- The last pose is the clip's end, also when the rate does not divide its length.
			local second = if at.frames == 1 then 0 else clip.seconds * frame / (at.frames - 1)
			writePose(model, clip, second, movers, scale, poses, (at.first + frame) * width)
		end
	end
	return poses, info, rows
end

local function joined(pieces: { buffer }): buffer
	local length = 0
	for _, piece in pieces do
		length += buffer.len(piece)
	end
	local out, at = buffer.create(length), 0
	for _, piece in pieces do
		buffer.copy(out, at, piece)
		at += buffer.len(piece)
	end
	return out
end

local function bakeMoving(glb: buffer, params: Json): (Json, buffer)
	local model = open(glb)
	local movers, firstOfSkin, holdNode = readMovers(model)
	local parts = readParts(model, firstOfSkin, holdNode)
	local poses, clips, rows = bakeClips(model, movers, params)
	local pieces: { buffer }, at, described = { poses }, buffer.len(poses), {}
	for _, part in parts do
		local vertices, indices = joined(part.vertices), buffer.create(#part.indices * 4)
		for i, index in part.indices do
			buffer.writeu32(indices, (i - 1) * 4, index)
		end
		local material = part.material and model.gltf.materials[part.material + 1]
		table.insert(described, {
			name = material and material.name or "part",
			image = part.picture,
			vertices = at,
			vertex_count = part.count,
			indices = at + buffer.len(vertices),
			index_count = #part.indices,
		})
		table.insert(pieces, vertices)
		table.insert(pieces, indices)
		at += buffer.len(vertices) + buffer.len(indices)
	end
	return { version = 1, joints = #movers, poses = rows, clips = clips, parts = described }, joined(pieces)
end

return {
	mesh = {
		inputs = { model = "bytes" },
		outputs = { mesh = "json", texture = "bytes" },
		-- params.texture: the texture2d asset id the mesh names (required).
		-- params.scale: uniform scale applied to every position (default 1).
		run = function(inputs: { model: buffer }, params: { texture: string?, scale: number? })
			local glb = inputs.model
			if typeof(params) ~= "table" or type(params.texture) ~= "string" or params.texture == "" then
				fail("params.texture must name the texture2d asset this mesh uses")
			end
			local scale = params.scale or 1
			local model = open(glb)
			local gltf, accessor = model.gltf, model.accessor

			local positions: { number }, uvs: { number }, indices: { number } = {}, {}, {}
			local texture: buffer? = nil
			local function visit(nodeIndex: number, parent: { number })
				local node = gltf.nodes[nodeIndex + 1] or fail(`node {nodeIndex} does not exist`)
				local localMatrix = node.matrix
					or compose(node.translation or { 0, 0, 0 }, node.rotation or { 0, 0, 0, 1 }, node.scale or { 1, 1, 1 })
				local m = multiply(parent, localMatrix)
				if node.mesh then
					local det = m[1] * (m[6] * m[11] - m[10] * m[7]) - m[5] * (m[2] * m[11] - m[10] * m[3]) + m[9] * (m[2] * m[7] - m[6] * m[3])
					for _, primitive in gltf.meshes[node.mesh + 1].primitives do
						if (primitive.mode or 4) ~= 4 then
							fail("only triangle primitives are supported")
						end
						local attributes = primitive.attributes
						local points = accessor(attributes.POSITION or fail("a primitive has no POSITION"))
						local count = #points // 3
						local coords = if attributes.TEXCOORD_0 then accessor(attributes.TEXCOORD_0) else nil
						local base = #positions // 3
						for v = 0, count - 1 do
							local x, y, z = points[v * 3 + 1], points[v * 3 + 2], points[v * 3 + 3]
							table.insert(positions, (m[1] * x + m[5] * y + m[9] * z + m[13]) * scale)
							table.insert(positions, (m[2] * x + m[6] * y + m[10] * z + m[14]) * scale)
							table.insert(positions, (m[3] * x + m[7] * y + m[11] * z + m[15]) * scale)
							-- glTF UVs start at the top; static meshes at the bottom.
							table.insert(uvs, if coords then coords[v * 2 + 1] else 0)
							table.insert(uvs, if coords then 1 - coords[v * 2 + 2] else 0)
						end
						local list = if primitive.indices then accessor(primitive.indices) else nil
						local total = if list then #list else count
						for t = 0, total // 3 - 1 do
							local a = if list then list[t * 3 + 1] else t * 3
							local b = if list then list[t * 3 + 2] else t * 3 + 1
							local c = if list then list[t * 3 + 3] else t * 3 + 2
							-- A mirroring transform reverses winding; keep faces outward.
							if det < 0 then
								b, c = c, b
							end
							table.insert(indices, base + a)
							table.insert(indices, base + b)
							table.insert(indices, base + c)
						end
						local picture = if texture then nil else model.pictureOf(primitive.material)
						if picture then
							texture = model.image(picture)
						end
					end
				end
				for _, child in node.children or {} do
					visit(child, m)
				end
			end
			for _, root in sceneNodes(gltf) do
				visit(root, IDENTITY)
			end
			if #indices < 3 then
				fail("the default scene has no triangles")
			end
			return {
				mesh = { version = 1, positions = positions, uvs = uvs, indices = indices, texture = params.texture },
				texture = texture or fromHex(WHITE_PNG),
			}
		end,
	},
	moving = {
		inputs = { model = "bytes" },
		outputs = { info = "json", data = "bytes" },
		-- params.fps: poses kept per second (default 30); between two the GPU blends.
		-- params.scale: uniform scale (default 1).
		-- params.clips: the names of the clips to keep (default all).
		run = function(inputs: { model: buffer }, params: Json)
			local info, data = bakeMoving(inputs.model, if typeof(params) == "table" then params else {})
			return { info = info, data = data }
		end,
	},
	image = {
		inputs = { model = "bytes" },
		outputs = { image = "bytes" },
		-- params.index: which of the file's images, from 0.
		run = function(inputs: { model: buffer }, params: { index: number? })
			return { image = open(inputs.model).image(params.index or 0) }
		end,
	},
}
