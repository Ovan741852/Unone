--!nonstrict
local World = require("../modules/world")
local function near(a: any, b: any, what: string?) if type(a)~="number" or math.abs(a-b)>1e-4 then error(`{what or "value"}: {tostring(a)} is not {tostring(b)}`, 2) end end

-- copies: filled again in every frame, sent only when there is something to say
local sent: {string} = {}
local geometry = {setInstances=function(id, b, n) table.insert(sent, `{id}:{n}`);assert(buffer.len(b)>=n*64) end}
local function told() table.sort(sent);local s=table.concat(sent," ");table.clear(sent);return s end
local set = World.copies()
set.pool("tree",2);set.pool("ground",1).still=true
set.pool("car",1).line="outline"
local function one(id) set.put(id, 1,2,3, 4,5,6, 7,8,9, 10,11,12, .25,.5,.75,1) end
set.clear();one("tree");one("tree");one("tree");one("car");one("ground");one("nowhere");set.all.ground.new=true
set.send(geometry)
assert(told()=="car:1 ground:1 outline:1 tree:2","a full buffer takes no more, an unknown mesh nothing")
for k=0,11 do near(buffer.readf32(set.all.car.b,k*4),k+1) end
near(buffer.readf32(set.all.car.b,48),.25);near(buffer.readf32(set.all.car.b,60),1)
set.clear();one("tree");set.send(geometry)
assert(told()=="car:0 outline:0 tree:1","what is gone is taken away once, what is still stays")
set.clear();one("tree");set.send(geometry)
assert(told()=="tree:1")
assert(set.all.ground.n==1)

-- the camera: the middle of the picture is the target, and seeing and picking are the same way there and back
local view: any = {aspect=16/9}
World.aim(view, 3,12,20, 1,0,-2, 40)
local u,v,d = World.see(view,1,0,-2)
near(u,.5);near(v,.5);near(d,view.far)
for _,p in {{4,-6},{-5,3},{1,-2}} do
	u,v = World.see(view,p[1],0,p[2])
	local x,z = World.pick(view,u,v)
	near(x,p[1],"x");near(z,p[2],"z")
	u,v = World.see(view,p[1],1.5,p[2])
	x,z = World.pick(view,u,v,1.5)
	near(x,p[1],"x above");near(z,p[2],"z above")
end
near(view.right.y,0);near(view.up.x*view.back.x+view.up.y*view.back.y+view.up.z*view.back.z,0)
u,v = World.see(view,view.eye.x+view.back.x,view.eye.y+view.back.y,view.eye.z+view.back.z)
assert(u==-9 and v==-9,"behind the eye")
u = World.see(view,1+view.right.x,view.right.y,-2+view.right.z)
assert(u>.5,"right is right")
World.aim(view, 0,5,20, 0,5,0, 40)
assert(World.pick(view,.5,.9)==nil and World.pick(view,.5,.1)~=nil,"over the horizon there is no floor")
World.aim(view, 0,10,0, 0,0,0, 40)
near(view.right.x,1,"straight down there is still a right")
World.aim(view, 0,0,10, 0,0,0, 40, 1,0,0)
near(view.up.x,1,"another way up")

local vertices, indices = World.card(true)
assert(buffer.len(vertices)==144 and buffer.len(indices)==24)
near(buffer.readf32(vertices,2*36+4),1);near(buffer.readf32(vertices,2*36+8),0);near(buffer.readf32(vertices,2*36+16),1);near(buffer.readf32(vertices,32),1)
near(buffer.readf32((World.card()),2*36+8),1)
print("world arithmetic passed")
