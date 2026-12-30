--!strict
-- The arithmetic under a game in three dimensions: buffers of copies that are filled again in every frame, and one camera.
-- What is drawn, how the camera moves and what a colour means stay with the game.
export type Point = {x: number, y: number, z: number}
-- Where the picture is taken from. A game may keep these fields in a table of its own.
export type View = {
	eye: Point, at: Point,
	back: Point, right: Point, up: Point, -- unit vectors; back points from the target to the eye
	fov: number, half: number, far: number, -- degrees; the tangent of half of it; from the eye to the target
	aspect: number, -- width over height, kept by the game
	[string]: any,
}
export type Copies = {
	b: buffer, n: number, cap: number,
	was: number, -- how many were sent last
	still: boolean?, new: boolean?, -- still: they stay from frame to frame and are sent again only when new is set
	line: string?, -- another mesh drawn at the same places, such as an outline
}
type Geometry = {setInstances: (string, buffer, number) -> ()}
local sqrt, tan, rad, f32 = math.sqrt, math.tan, math.rad, buffer.writef32

-- One set of buffers: `all[id]` holds the copies of the mesh `id`.
local function copies()
	local all: {[string]: Copies} = {}
	local set = {all=all}
	function set.pool(id: string, cap: number): Copies
		local p: Copies = {b=buffer.create(cap*64),n=0,cap=cap,was=-1}
		all[id] = p
		return p
	end
	-- One copy more: three axes, the place, and four numbers from 0 to 1 that the shader reads. Nothing happens when the mesh
	-- has no buffer yet or its buffer is full. The engine refuses a number outside 0..1, so clamp what may leave it.
	function set.put(id: string, ax: number, ay: number, az: number, bx: number, by: number, bz: number, cx: number, cy: number, cz: number,
		x: number, y: number, z: number, r: number, g: number, b: number, a: number)
		local p = all[id]
		if not p then return end
		local n = p.n
		if n >= p.cap then return end
		p.n = n+1
		local q, o = p.b, n*64
		f32(q,o,ax);f32(q,o+4,ay);f32(q,o+8,az);f32(q,o+12,bx);f32(q,o+16,by);f32(q,o+20,bz);f32(q,o+24,cx);f32(q,o+28,cy);f32(q,o+32,cz)
		f32(q,o+36,x);f32(q,o+40,y);f32(q,o+44,z);f32(q,o+48,r);f32(q,o+52,g);f32(q,o+56,b);f32(q,o+60,a)
	end
	-- Before a frame is filled; what is still stays.
	function set.clear()
		for _, p in all do if not p.still then p.n = 0 end end
	end
	-- After it: every mesh that has copies, or had some in the last frame.
	function set.send(geometry: Geometry)
		for id, p in all do
			if p.still then
				if not p.new then continue end
				p.new = nil
			elseif p.n == 0 and p.was == 0 then
				continue
			end
			geometry.setInstances(id, p.b, p.n)
			if p.line then geometry.setInstances(p.line, p.b, p.n) end
			p.was = p.n
		end
	end
	return set
end

-- Two triangles from -1 to 1, white, with a picture from 0 to 1: standing (x and y) or lying (x and z).
local function card(standing: boolean?): (buffer, buffer)
	local v, i = buffer.create(4*36), buffer.create(24)
	for k, p in {{-1,-1},{1,-1},{1,1},{-1,1}} do
		local o = (k-1)*36
		f32(v,o,p[1]);f32(v,o+(if standing then 4 else 8),p[2]);f32(v,o+12,(p[1]+1)/2);f32(v,o+16,(p[2]+1)/2)
		for q = 0, 3 do f32(v,o+20+q*4,1) end
	end
	for k, q in {0,1,2,0,2,3} do buffer.writeu32(i,(k-1)*4,q) end
	return v, i
end

-- Stands the view at e and turns it to t. u: which way is up, where it is not y.
local function aim(view: View, ex: number, ey: number, ez: number, tx: number, ty: number, tz: number, fov: number, ux: number?, uy: number?, uz: number?)
	local bx, by, bz = ex-tx, ey-ty, ez-tz
	local far = sqrt(bx*bx+by*by+bz*bz)+1e-6
	bx /= far;by /= far;bz /= far
	local vx, vy, vz = ux or 0, uy or 1, uz or 0
	local rx, ry, rz = vy*bz-vz*by, vz*bx-vx*bz, vx*by-vy*bx
	local m = sqrt(rx*rx+ry*ry+rz*rz)
	if m < 1e-3 then rx, ry, rz, m = 1, 0, 0, 1 end -- it looks straight along the way up
	rx /= m;ry /= m;rz /= m
	view.eye, view.at = {x=ex,y=ey,z=ez}, {x=tx,y=ty,z=tz}
	view.back, view.right, view.up = {x=bx,y=by,z=bz}, {x=rx,y=ry,z=rz}, {x=by*rz-bz*ry,y=bz*rx-bx*rz,z=bx*ry-by*rx}
	view.fov, view.half, view.far = fov, tan(rad(fov/2)), far
end

-- A place of the world on the picture: 0..1 from the left and from the bottom, and how far ahead it lies. Behind the eye it is -9, -9.
local function see(view: View, x: number, y: number, z: number): (number, number, number)
	local e, b, u, r = view.eye, view.back, view.up, view.right
	local dx, dy, dz = x-e.x, y-e.y, z-e.z
	local d = -(dx*b.x+dy*b.y+dz*b.z)
	if d < .1 then return -9, -9, d end
	local h = d*view.half
	return ((dx*r.x+dy*r.y+dz*r.z)/(h*view.aspect)+1)/2, ((dx*u.x+dy*u.y+dz*u.z)/h+1)/2, d
end

-- The way out of the eye through a place of the picture (0..1, v upwards).
local function ray(view: View, u: number, v: number): (number, number, number)
	local x, y = (u*2-1)*view.half*view.aspect, (v*2-1)*view.half
	local b, w, r = view.back, view.up, view.right
	return r.x*x+w.x*y-b.x, r.y*x+w.y*y-b.y, r.z*x+w.z*y-b.z
end

-- That place on the floor, or on a level above it: x and z. Nil when it lies at the horizon or over it.
local function pick(view: View, u: number, v: number, level: number?): (number?, number?)
	local dx, dy, dz = ray(view, u, v)
	if dy > -.02 then return nil, nil end
	local t = ((level or 0)-view.eye.y)/dy
	return view.eye.x+dx*t, view.eye.z+dz*t
end

return {copies=copies, card=card, aim=aim, see=see, ray=ray, pick=pick}
