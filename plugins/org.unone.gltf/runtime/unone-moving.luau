--!strict
-- Many copies of a glTF model that each play their own clip, for models the
-- `moving` node of import/unone-gltf.luau baked. The graphics card moves the
-- vertices: a copy costs 112 bytes a frame, whatever the model's size.
--
--   local knights = Moving.new(api, {id = "knight", material = "knight", asset = "knight",
--       textures = {"texture://knight-0"}, copies = 64})
--   -- every frame
--   knights:begin()
--   knights:add({x = 1, y = 0, z = 2, turn = angle, clip = "run", time = seconds})
--   knights:finish()

export type Copy = {
	x: number,
	y: number,
	z: number,
	-- Radians around the up axis; 0 faces +z.
	turn: number?,
	size: number?,
	-- Its own size along its right, up and front, times `size`: a squash or a stretch.
	sizes: { number }?,
	-- Radians around its own right-hand axis: positive tips the front down.
	lean: number?,
	clip: string,
	-- Seconds into the clip. A clip starts again after its end unless `once`.
	time: number,
	once: boolean?,
	-- A second clip and how much of it shows, 0..1: a change of clip that fades.
	from: string?,
	from_time: number?,
	from_once: boolean?,
	from_weight: number?,
	red: number?,
	green: number?,
	blue: number?,
	opacity: number?,
	-- Four numbers for the material's own fragment stage (copy_extra).
	extra: { number }?,
}

export type Options = {
	-- Names the meshes and data textures; one per material.
	id: string,
	-- The scene.shader_materials entry with the plugin's vertex stage.
	material: string,
	-- data://<asset>.moving and data://<asset>.info
	asset: string,
	-- The texture of each image in the file, in its order.
	textures: { string },
	-- The most copies expected; more make the buffers grow.
	copies: number?,
	blend: string?,
	double_sided: boolean?,
	-- How far a vertex stage of your own puts vertices outside the model, in its units. Players skip copies the camera
	-- does not see; those of `also` are only skipped when this is given, since only the game knows where they reach.
	reach: number?,
}

type Clip = { first: number, frames: number, seconds: number }
type State = {
	api: any,
	id: string,
	clips: { [string]: Clip },
	parts: { string },
	room: number,
	count: number,
	places: buffer,
	copies: buffer,
}

local Moving = {}
Moving.__index = Moving
export type Moving = typeof(setmetatable({} :: State, Moving))

local PLACE, COPY = 64, 48

local function cut(data: buffer, at: number, length: number): buffer
	local out = buffer.create(length)
	buffer.copy(out, 0, data, at, length)
	return out
end

local function reserve(self: Moving, room: number)
	local places, copies = buffer.create(room * PLACE), buffer.create(room * COPY)
	buffer.copy(places, 0, self.places)
	buffer.copy(copies, 0, self.copies)
	self.room, self.places, self.copies = room, places, copies
end

-- Looked up by name, so that a game still starts on players whose engine has no setBounds or setLevels; those draw
-- every copy in full detail.
local function setIfKnown(api: any, name: string, mesh: string, value: any)
	local known, set: any = pcall(function(): any
		return api["geometry3d"][name]
	end)
	if known then
		set(mesh, value)
	end
end

local function addMeshes(self: Moving, id: string, options: Options, info: any, data: buffer, reach: number?)
	local api = self.api
	api.shader.setTexture(options.material, "poses", { data = self.id .. ".poses" })
	api.shader.setTexture(options.material, "copies", { data = self.id .. ".copies" })
	for index, part in info.parts do
		local mesh = `{id}.{index}`
		api.geometry3d.set(mesh, {
			vertices = cut(data, part.vertices, part.vertex_count * 80),
			indices = cut(data, part.indices, part.index_count * 4),
			texture = if part.image then options.textures[part.image + 1] else nil,
			material = { shader = options.material, blend = options.blend, double_sided = options.double_sided },
		})
		api.geometry3d.setInstances(mesh, self.places, 0)
		if reach and info.radius then
			local x, y, z = table.unpack(info.center)
			setIfKnown(api, "setBounds", mesh, { center = { x = x, y = y, z = z }, radius = info.radius + reach })
			local levels = {}
			for _, level in part.levels or {} do
				table.insert(levels, { indices = cut(data, level.indices, level.index_count * 4), size = level.size })
			end
			setIfKnown(api, "setLevels", mesh, levels)
		end
		table.insert(self.parts, mesh)
	end
end

function Moving.new(api: any, options: Options): Moving
	local info = api.assets.load("data://" .. options.asset .. ".info")
	local data = api.assets.load("data://" .. options.asset .. ".moving")
	local self = setmetatable({
		api = api,
		id = options.id,
		clips = info.clips,
		parts = {},
		room = 0,
		count = 0,
		places = buffer.create(0),
		copies = buffer.create(0),
	} :: State, Moving)
	reserve(self, options.copies or 16)
	local width = info.joints * 3
	api.texture.set(self.id .. ".poses", { width = width, height = info.poses, format = "rgba32f", data = cut(data, 0, width * info.poses * 16) })
	api.texture.set(self.id .. ".copies", { width = 3, height = self.room, format = "rgba32f", data = self.copies })
	addMeshes(self, self.id, options, info, data, options.reach or 0)
	return self
end

-- Draws every copy once more with another material, such as one that lays the
-- model flat for its shadow. `options.id` names the new meshes, and `options.reach`
-- says how far that material puts vertices outside the model (a shadow's length).
function Moving.also(self: Moving, options: Options)
	local api = self.api
	addMeshes(self, options.id, options, api.assets.load("data://" .. options.asset .. ".info"), api.assets.load("data://" .. options.asset .. ".moving"), options.reach)
end

-- The length of a clip in seconds.
function Moving.seconds(self: Moving, clip: string): number
	return self.clips[clip].seconds
end

function Moving.begin(self: Moving)
	self.count = 0
end

local function writeClip(self: Moving, at: number, name: string, time: number, once: boolean?)
	local clip = self.clips[name] or error(`MOVING_CLIP_UNKNOWN: "{self.id}" has no clip "{name}"`)
	local last = clip.frames - 1
	local frame = 0
	if last > 0 then
		local part = time / clip.seconds
		frame = (if once then math.clamp(part, 0, 1) else part % 1) * last
	end
	local whole = math.min(math.floor(frame), last)
	buffer.writef32(self.copies, at, clip.first + whole)
	buffer.writef32(self.copies, at + 4, clip.first + math.min(whole + 1, last))
	buffer.writef32(self.copies, at + 8, frame - whole)
end

-- The copy's right, up and front as they land in the world.
local function writeAxes(places: buffer, at: number, copy: Copy)
	local turn, lean, size, sizes = copy.turn or 0, copy.lean or 0, copy.size or 1, copy.sizes
	local wide = if sizes then sizes[1] * size else size
	local tall = if sizes then sizes[2] * size else size
	local deep = if sizes then sizes[3] * size else size
	local c, s, up, front = math.cos(turn), math.sin(turn), math.cos(lean), math.sin(lean)
	buffer.writef32(places, at, c * wide)
	buffer.writef32(places, at + 4, 0)
	buffer.writef32(places, at + 8, -s * wide)
	buffer.writef32(places, at + 12, s * front * tall)
	buffer.writef32(places, at + 16, up * tall)
	buffer.writef32(places, at + 20, c * front * tall)
	buffer.writef32(places, at + 24, s * up * deep)
	buffer.writef32(places, at + 28, -front * deep)
	buffer.writef32(places, at + 32, c * up * deep)
end

function Moving.add(self: Moving, copy: Copy)
	if self.count == self.room then
		reserve(self, self.room * 2)
	end
	local places, copies = self.places, self.copies
	local at, row = self.count * PLACE, self.count * COPY
	self.count += 1
	writeAxes(places, at, copy)
	buffer.writef32(places, at + 36, copy.x)
	buffer.writef32(places, at + 40, copy.y)
	buffer.writef32(places, at + 44, copy.z)
	buffer.writef32(places, at + 48, copy.red or 1)
	buffer.writef32(places, at + 52, copy.green or 1)
	buffer.writef32(places, at + 56, copy.blue or 1)
	buffer.writef32(places, at + 60, copy.opacity or 1)
	writeClip(self, row, copy.clip, copy.time, copy.once)
	local weight = if copy.from then copy.from_weight or 0 else 0
	if copy.from and weight > 0 then
		writeClip(self, row + 16, copy.from, copy.from_time or 0, copy.from_once)
	end
	buffer.writef32(copies, row + 28, weight)
	local extra = copy.extra
	for i = 0, 3 do
		buffer.writef32(copies, row + 32 + i * 4, if extra then extra[i + 1] or 0 else 0)
	end
end

function Moving.finish(self: Moving)
	local api = self.api
	if self.count > 0 then
		api.texture.set(self.id .. ".copies", { width = 3, height = self.room, format = "rgba32f", data = self.copies })
	end
	for _, mesh in self.parts do
		api.geometry3d.setInstances(mesh, self.places, self.count)
	end
end

return Moving
