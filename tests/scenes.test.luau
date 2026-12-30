--!strict
local Scenes = require("../modules/scenes")
local plan: Scenes.Declaration = {
	start="menu", bundles={shared={"data://start"}, town={"data://town"}, beach={"data://beach"}, cave={}},
	scenes={
		menu={bundles={"shared","town"},next={"race","end"}},
		race={bundles={"shared","beach"},next={"end"}},
		["end"]={bundles={"cave"}},
	},
	loose={"data://car","texture://car"}, deferred={"data://town","data://beach","data://car"},
}
local rows: {[string]: string} = {}
local modes: {[string]: string} = {}
local state: {[string]: string} = {}
local desired: {[string]: string} = {}
local calls, retries, requests, builds = 0, 0, 0, 0
local owners: {[string]: boolean} = {}
local function receipt(id: string)
	calls += 1
	return {state=rows[id] or "idle", requested=modes[id], error="offline"}
end
local api = {assets={
	load=function(id: string) assert(id=="data://unone/scenes"); return plan end,
	groups={
		setOwner=function(key: string, wanted: {[string]: "load" | "preload"})
			calls += 1
			owners[key]=true
			desired=table.clone(wanted) :: any
		end,
		status=receipt,
		retry=function(id: string) assert(rows[id]=="error"); retries+=1 end,
	},
	request=function(id: string)
		assert(id~="data://start")
		requests+=1
		state[id]="loading"
	end,
	release=function(id: string) state[id]=nil end,
	status=function(id: string) return {state=state[id], error="read failed"} end,
},ui={setRoot=function(root: any) assert(root.children[1].kind=="panel"); return true end}}
local k, entered = 0, ""
local s=Scenes.create(api,{
	close=0.2,open=0.3,
	cover=function(x) k=x end,
	enter={menu=function() entered..="M" end,race=function(o) assert(o.with==42); entered..="R" end},
	build={race=function(o) assert(o.with==42); builds+=1; return builds==2 end},
})
s.open("menu")
s.update(0)
-- The start scene's groups are in before their receipts are; deferred data still counts.
assert(k==1 and not s.current() and s.status().ready==2 and desired.beach==nil and state["data://beach"]==nil)
rows.shared, rows.town="ready","ready"
s.update(0.1)
assert(not s.current() and s.status().ready==2)
state["data://town"]="ready"
s.update(0.1)
assert(not s.busy() and k==0 and entered=="M")
s.update(0.1)
assert(desired.beach=="preload" and desired.cave==nil and state["data://beach"]=="loading")
rows.beach="ready"
s.update(0.1)
assert(not desired.cave)
state["data://beach"]="ready"
s.update(0.1)
s.update(0.1)
assert(desired.cave=="preload")
rows.cave="ready"
s.update(0.1)
local before=calls
for _=1,5000 do s.update(1/60) end
assert(calls==before)
s.prepare("race",{assets=plan.loose})
s.update(0.1)
assert(desired["texture://car"]=="preload" and state["data://car"]=="loading" and not s.busy())
rows["texture://car"],state["data://car"]="ready","ready"
s.update(0.1)
s.open("race",{assets=plan.loose,with=42})
s.update(0.1)
assert(k==0.5 and s.current()=="menu" and s.coming()=="race" and s.busy())
s.update(0.1)
assert(k==1 and builds==1 and entered=="MR" and s.current()=="race")
assert(not desired.town and not state["data://town"] and desired.shared=="load" and desired.cave=="preload")
s.update(0.15)
assert(k==0.5 and builds==2)
s.update(0.15)
assert(not s.coming() and not s.busy() and k==0 and entered=="MR")
s.open("end")
s.update(0.2)
s.update(0.3)
assert(s.current()=="end" and not s.busy() and not desired.shared and not state["data://car"])
-- Released selectors still report ready in the tick that asks for them again.
s.open("race",{assets={"texture://car"},with=42})
s.update(0.2)
assert(s.current()=="end" and s.status().ready==0)
rows.beach,rows["texture://car"]="error","loading"
state["data://beach"]="failed"
s.update(0.1)
assert(k==1 and s.status().error and retries==0)
local n=requests
s.update(0.26)
assert(retries==1 and requests==n+1)
s.update(0.26)
assert(retries==1)
s.update(0.26)
assert(retries==2)
s.update(20)
assert(s.status().stuck and k==1)
-- A scene that fails to arrive gives up what was only fetched ahead.
assert(desired.beach=="load" and not desired.cave)
s.open("end")
s.update(0)
s.update(0.3)
assert(not s.busy() and not s.status().stuck and entered=="MR" and k==0)
s.open("menu")
s.update(0.1)
s.open("end")
s.update(0.1)
assert(k==1 and entered=="MR")
s.update(0.3)
assert(not s.busy() and entered=="MR")

-- Headless ignores the group, never the data. Instances own separate holds.
rows.shared,rows.town="unsupported","unsupported"
local h=Scenes.create(api,{},plan)
h.open("menu")
h.update(0)
assert(h.busy() and not h.current())
state["data://town"]="ready"
h.update(0)
assert(h.current()=="menu" and not h.busy())
local count=0
for _ in owners do count+=1 end
assert(count==2)

-- A late loose receipt alone must keep the cover closed.
local items: {string}={}
for i=1,300 do
	local id="texture://"..i
	items[i]=id
	rows[id]="ready"
end
local large=Scenes.create(api,{}, {start="a",bundles={},loose=items,scenes={a={bundles={}}}})
large.open("a",{assets=items})
large.update(0)
assert(large.busy() and large.status().ready==0)
for _,limit in {128,256,300} do
	for i,id in items do rows[id]=if i<=limit then "ready" else "loading" end
	large.update(0.01)
	assert(large.status().ready==limit and large.busy()==(limit<300))
end
assert(large.current()=="a")

-- An immediate first scene never flashes a curtain. A release can still be
-- queued behind other receipts when the very same loose ID is wanted again.
local draws=0
local back=Scenes.create(api,{open=0,close=0,cover=function() draws+=1 end},
	{start="a",bundles={},loose=items,scenes={a={bundles={}},b={bundles={}}}})
back.open("a")
back.update(0)
assert(draws==0 and not back.busy())
local id=items[300]
back.open("b",{assets={id}})
back.update(0)
assert(back.busy())
back.update(0)
assert(back.current()=="b")
back.open("a")
back.update(0)
modes[id]="unload"
back.open("b",{assets={id}})
for _=1,3 do back.update(0) end
assert(back.current()=="a" and not desired[id])
rows[id]="unloaded"
back.update(0)
assert(back.busy() and desired[id]=="load")
modes[id], rows[id]="load","ready"
back.update(0)
assert(back.current()=="b" and not back.busy())

-- The loading screen left with the start scene's pictures in, so the first picture is the game, receipts or not.
rows, modes, state = {}, {}, {}
local first=Scenes.create(api,{cover=false})
first.open("menu")
state["data://town"]="ready"
first.update(0)
state["data://town"]="ready"
first.update(0)
assert(first.current()=="menu" and not first.busy() and not first.curtain())
-- A curtain in the game's own root. Afterwards a receipt counts for the same groups like for any other.
first.open("race",{with=42})
first.update(0.11)
local panel=assert(first.curtain())
assert(math.abs(panel.style.background[4]-0.5)<1e-6)
first.update(1)
assert(first.busy() and first.status().ready==0)
rows.shared,rows.beach,state["data://beach"]="ready","ready","ready"
first.update(0)
first.update(1)
assert(first.current()=="race" and not first.busy() and not first.curtain())
-- One scene that cannot be fetched ahead does not hold up the others for ever.
local shy=Scenes.create(api,{cover=false},{start="a",bundles={x={"texture://x"},y={"texture://y"}},scenes={a={bundles={},next={"b","c"}},b={bundles={"x"}},c={bundles={"y"}}}})
shy.open("a")
shy.update(0)
rows.x="error"
for _=1,14 do shy.update(1) end
assert(desired.x=="preload" and not desired.y)
shy.update(1);shy.update(1);shy.update(1)
assert(desired.y=="preload")
-- One file that never comes does not keep a patient game behind the curtain for ever.
local late=0
local patient=Scenes.create(api,{cover=false,patience=5,enter={b=function() late+=1 end}},{start="a",bundles={x={"texture://x"}},scenes={a={bundles={}},b={bundles={"x"}}}})
patient.open("a")
patient.update(0)
patient.open("b")
for _=1,4 do patient.update(1) end
assert(late==0 and patient.busy() and patient.status().ready==0)
patient.update(1)
patient.update(1)
assert(late==1 and patient.current()=="b" and not patient.busy())
-- One change of scene may take its own time.
local shade=0
local paced=Scenes.create(api,{close=0,open=0,cover=function(k) shade=k end},{start="a",bundles={},scenes={a={bundles={}},b={bundles={}}}})
paced.open("a")
paced.update(0)
assert(not paced.busy())
paced.open("b",{close=1,open=2})
paced.update(0.5)
assert(math.abs(shade-0.5)<1e-6 and paced.current()=="a")
paced.update(0.5)
paced.update(1)
assert(math.abs(shade-0.5)<1e-6 and paced.current()=="b")
paced.update(1)
assert(shade==0 and not paced.busy())
paced.open("a")
paced.update(0)
assert(paced.current()=="a" and not paced.busy())
assert(not pcall(paced.open,"b",{close=-1} :: Scenes.Options))

-- A change can wait for more bundles than its scene names; the next one lets go of them.
local need: {[string]: string}, received: {[string]: string} = {}, {}
local yard: Scenes.Declaration={start="a",bundles={ground={},shop={"data://shelf"},far={}},deferred={"data://shelf"},scenes={a={bundles={"ground"}},b={bundles={"ground","far"}}}}
local more=Scenes.create({assets={
	load=function() end,request=function(id: string) received[id]="loading" end,release=function(id: string) received[id]=nil end,
	status=function(id: string) return {state=received[id]} end,
	groups={setOwner=function(_, wanted: {[string]: any}) need=table.clone(wanted) end,retry=function() end,
		status=function(id: string) return {state=received[id],requested=need[id]} end},
}} :: any,{cover=function() end,close=0,open=0,declaration=yard},yard)
more.open("a",{bundles={"shop"}})
more.update(0)
assert(need.shop=="load" and received["data://shelf"]=="loading" and not more.current() and more.status().total==3)
received.shop,received["data://shelf"]="ready","ready"
more.update(0.1)
assert(more.current()=="a" and not more.busy())
more.prepare("a",{bundles={"far"}})
more.update(0.1)
assert(need.far=="preload" and need.shop)
received.far,received.ground="ready","ready"
more.update(0.1)
more.open("b")
more.update(0.1)
assert(more.current()=="b" and not need.shop and not received["data://shelf"])
assert(not pcall(more.open,"b",{bundles={"nowhere"}} :: Scenes.Options))
-- A hint has no owner, deferred request or receipt. Only selected members do.
local hints: {string} = {}
local pools: Scenes.Declaration = {
	start="a", bundles={warm={}, cars={"texture://blue","data://blue"}, saved={"texture://red"}},
	scenes={a={bundles={},next={"b"},fetch={"cars"}},b={bundles={"warm"}}},
}
local fake = table.clone(api.assets) :: any
fake.fetchBundle = function(name: string) table.insert(hints,name) end
local download=Scenes.create({assets=fake},{cover=false,close=0,open=0},pools)
download.open("a")
download.fetch({bundles={"saved"}})
assert(not hints[1],"not while a scene opens")
download.update(0)
download.update(0)
assert(not download.busy() and desired.warm=="preload")
assert(table.concat(hints,",")=="saved,cars" and download.status().total==0)
assert(not desired.cars and not desired.saved and not state["data://blue"])
rows.warm="ready"
download.prepare("b",{assets={"texture://red"}})
download.update(0)
download.update(0)
assert(desired["texture://red"]=="preload")
download.open("b",{assets={"texture://blue","data://blue"}})
download.update(0)
assert(download.status().total==3 and desired["texture://blue"]=="load" and api.assets.status("data://blue").state=="loading")
assert(not pcall(download.fetch,{bundles={"unknown"}} :: Scenes.FetchOptions))
local legacy=Scenes.create(api,{cover=false},pools)
legacy.open("a")
legacy.update(0)
legacy.fetch({bundles={"saved"}})
legacy.update(0)
legacy.update(0)
assert(not legacy.busy() and #hints==2)

-- A file that fails on the way. The scene opens without it after its patience, but its build may wait for it, and it goes on
-- being asked for: as the scene is built, and once it is open.
local come: {[string]: string}, asks, tries = {}, 0, 0
local broken: Scenes.Declaration={start="door",bundles={core={"data://rules"},extra={}},deferred={"data://rules"},scenes={door={bundles={}},a={bundles={"core","extra"}}}}
local rough: Scenes.Controller
rough=Scenes.create({assets={
	load=function() end,release=function() end,request=function(id: string) asks+=1;if asks==4 then come[id]="ready" end end,
	status=function(id: string) return {state=come[id] or "failed"} end,
	groups={setOwner=function() end,retry=function(id: string) tries+=1;if tries==5 then come[id]="ready" end end,status=function(id: string) return {state=come[id] or "error"} end},
}} :: any,{cover=function() end,close=0.2,open=0,patience=1,build={a=function() return rough.has("core") end}},broken)
come.core="ready"
rough.open("a")
assert(rough.shut()==nil and not rough.has("core") and not rough.has("extra"))
rough.update(0.3)
for _=1,2 do rough.update(0.3) end
assert(rough.current()==nil and math.abs((rough.shut() or 0)-0.6)<1e-6 and rough.status().ready==1 and math.abs(rough.status().since-0.3)<1e-6)
assert(rough.status().share>0.33 and rough.status().share<0.67)
rough.update(0.3)
assert(rough.current()=="a" and rough.busy() and not rough.has("core"),"it is built, and waits for the rules")
for _=1,20 do if rough.busy() then rough.update(0.5) end end
assert(rough.has("core") and not rough.busy(),"the rules came as it was built")
rough.update(0)
assert(not rough.has("extra") and rough.status().ready==2)
for _=1,40 do rough.update(0.5) end
assert(rough.has("extra") and rough.status().share==1,"and the rest while it was open")

local planned, exported=Scenes.planned({assets={load=function() return broken end}} :: any,nil)
assert(planned==broken and exported)
planned, exported=Scenes.planned({assets={load=function() error("no such asset") end}} :: any,function() return yard end)
assert(planned==yard and not exported)
print("scene transitions passed")
