--!strict
-- Official, pure Luau constructors over the existing UI transport.
-- The runtime supplies package metadata and the project's exact declaration.
-- Capture trusted intrinsics before authored Game code can shadow globals or
-- replace a public function's environment. Ownership grants depend on these.
local table, math, string = table, math, string
local assert, error, type, pairs, ipairs, tostring = assert, error, type, pairs, ipairs, tostring
local getmetatable, setmetatable, rawget, rawequal = getmetatable, setmetatable, rawget, rawequal
local metadata: any, declared: boolean, isManagedNode: (any) -> boolean, helpers: any = ...
type Fields = {[string]: boolean}
local placement: Fields = {rect=true,anchor=true,pivot=true,offset=true,size=true}
local styleFields: Fields = {
    font_family=true,font_size=true,font_weight=true,line_height=true,letter_spacing=true,
    color=true,text_align=true,vertical_align=true,wrap=true,overflow=true,padding=true,
    background=true,border_color=true,border_width=true,border_radius=true,opacity=true,
    text_shadow=true,
}
local insetFields: Fields = {left=true,top=true,right=true,bottom=true}
local themeFields: Fields = {text_input=true,text=true,button=true,slider=true,combobox=true,panel=true,image=true}
local surfaceFields: {[string]: Fields} = {
    panel={kind=true,style=true},
    image={kind=true,asset=true,fit=true,slice=true,alt=true,style=true},
}
local leafFields: {[string]: Fields} = {
    input_region={id=true,action=true,share_pointer=true},
    text_input={id=true,text=true,placeholder=true,max_length=true,focused=true,enabled=true,style=true},
    text={id=true,text=true,style=true},
    button={id=true,text=true,action=true,style=true},
    slider={id=true,text=true,action=true,style=true},
    combobox={id=true,text=true,action=true,expanded=true,style=true},
    panel={id=true,style=true,background_for=true},
    image={id=true,asset=true,fit=true,slice=true,alt=true,style=true,background_for=true},
    image_batch={id=true,quads=true,content=true,transform=true,pixel_snap=true,background_for=true,decorative_overlay=true},
}
local componentFields: Fields = {id=true,component=true,children=true,surface=true,follow=true}
local screenFields: Fields = {id=true,node=true,children=true,budget=true}
local sliderOptions: Fields = {id=true,value=true,min=true,max=true,step=true,axis=true,reverse=true}
local sliderViewFields: Fields = {rect=true,text=true,style=true,trackRect=true,hitPadding=true,enabled=true,action=true}
local rectFields: Fields = {x=true,y=true,width=true,height=true}
local scrollFields: Fields = {id=true,viewport=true,content=true,axis=true,enabled=true,inertia=true,deceleration=true,resetKey=true,wheelRect=true}
local virtualFields: Fields = {
    id=true,viewport=true,items=true,key=true,renderItem=true,rowHeight=true,gapY=true,
    enabled=true,inertia=true,deceleration=true,resetKey=true,wheelRect=true,
}
local virtualGridFields = table.clone(virtualFields)
virtualGridFields.columns = true
virtualGridFields.columnWidth = true
virtualGridFields.gapX = true
for _, fields in pairs(leafFields) do
    for key in pairs(placement) do fields[key] = true end
end
for key in pairs(placement) do componentFields[key] = true end
-- Quad coordinates are absolute stage coordinates, so batch bounds must be
-- authored in the same space instead of moving independently with an anchor.
leafFields.image_batch = {id=true,rect=true,quads=true,content=true,transform=true,pixel_snap=true,background_for=true,decorative_overlay=true}

local function available()
    assert(declared, "UI_PACKAGE_NOT_DECLARED: declare runtime_packages={['"..metadata.name.."']='"..metadata.version.."'} in project.unone.json (JSON: \"runtime_packages\":{\""..metadata.name.."\":\""..metadata.version.."\"})")
end

local function fields(value: any, allowed: Fields, path: string)
    assert(type(value)=="table", "UI_COMPONENT_PROPS: "..path.." must be a table")
    for key in pairs(value) do
        if type(key)~="string" or not allowed[key] then
            local hint = ""
            if (path=="slider" and (key=="value" or key=="min" or key=="max" or key=="step"))
                or (string.sub(path,1,12)=="createSlider" and (key=="onChange" or key=="onClick" or key=="onPress")) then
                hint = "; use createSlider({id=...,value=...,min=...,max=...,step=...}), publish control.view({rect=...}), and call control.update(api.input) once in Game.update; no callbacks"
            elseif key=="onClick" or key=="onPress" or key=="onChange" or key=="onclick" then
                hint = "; declare action='Meaning' and read api.input.wasPressed(action) once per press or api.input.isDown(action) while held; no UI callbacks or automatic value binding"
            elseif key=="placement" then
                hint = "; flatten placement fields into the props: rect or anchor+size, with optional pivot/offset"
            elseif path=="virtualList" and (key=="columns" or key=="columnWidth" or key=="gapX") then
                hint = "; use virtualGrid for columns, columnWidth and gapX"
            elseif key=="layout" or key=="relative" or key=="flex" or key=="gap" or key=="grid" then
                hint = "; use createResponsiveLayout(...).resolve(api.ui.getViewport()) and pass resolved.rect(id) explicitly; constructors do not lay out children; scroll content uses local coordinates"
            elseif key=="kind" then
                hint = "; the named constructor supplies kind"
            elseif key=="fontSize" then
                hint = "; use style={font_size=...} (vertical units)"
            end
            error("UI_COMPONENT_PROP: unknown "..path.." field "..tostring(key)..hint)
        end
    end
end

local function dense(value: any, path: string): number
    assert(type(value)=="table", "UI_COMPONENT_CHILDREN: "..path.." must be a dense array")
    local count, maximum = 0, 0
    for key in pairs(value) do
        assert(type(key)=="number" and key>=1 and key%1==0 and key<=16384,
            "UI_COMPONENT_CHILDREN: "..path.." must use consecutive integer keys starting at 1")
        count += 1
        maximum = math.max(maximum,key)
    end
    assert(count==maximum, "UI_COMPONENT_CHILDREN: "..path.." contains a hole")
    return count
end

-- Only private, transitively frozen portable values can be borrowed. Weak keys
-- do not keep retired views alive; metadata contains numbers, never table refs.
type OwnedStats = {work: number, height: number}
type OwnedGrant = number | OwnedStats
local immutableOwned: {[any]: OwnedGrant} = setmetatable({}, {__mode="k"}) :: any
-- Frozen results that hold a live virtual handle below them, with the same
-- grants. They are not owned: the handle is engine-owned mutable state, so
-- Core never trusts them and copies still walk into them. Only memo reads
-- them, to see that an identical construction holds the same handle.
local heldOwned: {[any]: OwnedGrant} = setmetatable({}, {__mode="k"}) :: any
-- Eight low bits hold height; common grants need no allocation of their own.
-- Keep the original numeric record fallback rather than add an admission bound
-- if future generated nodes exceed this private representation's exact range.
local function statsGrant(work: number, height: number): OwnedGrant
    if height<256 and work<=35184372088831 then return work*256+height end
    return {work=work,height=height}
end

local function grantWork(grant: OwnedGrant?): number?
    if grant==nil then return nil end
    if type(grant)=="number" then
        local packed = grant :: number
        return (packed-packed%256)/256
    end
    return (grant :: OwnedStats).work
end

-- Copy work (tables and scalars) of an owned immutable subtree.
local function ownedWork(item: any): number?
    return grantWork(immutableOwned[item])
end

-- Copy work of a result memo may hand back: owned, held, or a live virtual
-- handle, which counts as one (it is passed through, never copied).
local function resultWork(item: any): number?
    local grant = immutableOwned[item] or heldOwned[item]
    if grant~=nil then return grantWork(grant) end
    return if isManagedNode(item) then 1 else nil
end

-- Copy work of author props when every key in them equals the same key in the
-- private copy made the last time the same id was built, or nil at the first
-- difference. Only author keys are walked, and every one must exist in the
-- copy, so the walk is bounded by data that already passed admission; equal
-- total work then rules out keys the copy has and the props lack.
local function within(value: any, copied: any, depth: number): number?
    if depth>64 or getmetatable(value)~=nil then return nil end
    -- A live virtual handle matches only itself (below); its contents are
    -- engine-owned and change, so they are never compared.
    if depth>0 and (rawget(value,"id")~=nil and isManagedNode(value)
        or rawget(copied,"id")~=nil and isManagedNode(copied)) then return nil end
    local work = 1
    for key, child in pairs(value) do
        local other = rawget(copied,key)
        if rawequal(child,other) then
            if type(child)=="table" then
                -- The same live handle is the same node, whatever rows it
                -- shows now: it counts one, as copy and finish count it.
                local shared = ownedWork(child) or (if isManagedNode(child) then 1 else nil)
                if shared==nil then return nil end
                work += shared
            elseif child==0 and 1/child~=1/other then
                -- 0 and -0 are equal but serialize differently.
                return nil
            else
                work += 1
            end
        elseif type(child)=="table" and type(other)=="table" then
            local nested = within(child,other,depth+1)
            if nested==nil then return nil end
            work += nested
        else
            return nil
        end
    end
    return work
end

-- Clone borrowed author data with the original expanded depth/work accounting.
-- A shared immutable DAG still charges every occurrence, not just unique nodes.
-- Registered virtual nodes keep their separate mutable, engine-owned identity.
-- One copy runs at a time (nothing below calls copy), so its working state is
-- kept here instead of being allocated again for every constructor call.
local copyActive: {[any]: boolean} = {}
local copyRemaining = 0
local copyMutableRoot: boolean? = nil
local copySeal: boolean? = nil
-- `hint` is what the same place held in the previous result for the same id.
-- An author table equal to an owned hint is that hint, charged as a copy:
-- a result rebuilt every update shares its unchanged parts with the last one.
local function copyVisit(item: any, depth: number, hint: any): (any, number, boolean)
    copyRemaining -= 1
    assert(copyRemaining>=0 and depth<=64, "UI_COMPONENT_COPY: data exceeds copy limits")
    local startRemaining = copyRemaining
    local kind = type(item)
    if kind~="table" then
        assert(kind=="nil" or kind=="string" or kind=="number" or kind=="boolean",
            "UI_COMPONENT_COPY: only portable UI data can be copied")
        return item,0,false
    end
    local grant = immutableOwned[item]
    if grant==nil and depth>0 and type(hint)=="table" and not rawequal(hint,item) then
        local hinted = immutableOwned[hint]
        if hinted~=nil and within(item,hint,depth)==ownedWork(hint) then
            item,grant = hint,hinted
        end
    end
    if grant~=nil then
        local work: number,height: number
        if type(grant)=="number" then
            local packed=grant :: number
            height=packed%256;work=(packed-height)/256
        else
            local stats=grant :: OwnedStats
            work=stats.work;height=stats.height
        end
        copyRemaining -= work-1
        assert(copyRemaining>=0 and depth+height<=64, "UI_COMPONENT_COPY: data exceeds copy limits")
        return if depth==0 and copyMutableRoot then table.clone(item) else item,height,false
    end
    if isManagedNode(item) then return item,0,true end
    assert(not copyActive[item], "UI_COMPONENT_COPY: cyclic UI data")
    copyActive[item] = true
    -- The last result's table here usually has the same keys: start from a
    -- copy of it, already sized for them, rather than grow a table key by key.
    local hints = if type(hint)=="table" then hint else nil
    local result: any = if hints~=nil then table.clone(hints) else {}
    local childDepth = depth+1
    local height,managed = 0,false
    for key, child in pairs(item) do
        assert(type(key)=="string" or type(key)=="number", "UI_COMPONENT_COPY: invalid table key")
        if key=="children" then dense(child,"children") end
        local childKind = type(child)
        if childKind=="table" then
            local copied,childHeight,childManaged = copyVisit(child,childDepth,if hints then rawget(hints,key) else nil)
            result[key] = copied
            height=math.max(height,childHeight+1);managed=managed or childManaged
        else
            -- Scalars need validation and one work unit, not another Lua
            -- call. Allocate only visited entries so sparse source-table
            -- capacity cannot bypass the bounded portable-data copy.
            copyRemaining -= 1
            assert(copyRemaining>=0 and childDepth<=64, "UI_COMPONENT_COPY: data exceeds copy limits")
            assert(childKind=="nil" or childKind=="string" or childKind=="number" or childKind=="boolean",
                "UI_COMPONENT_COPY: only portable UI data can be copied")
            result[key] = child
            height=math.max(height,1)
        end
    end
    if hints~=nil then
        for key in pairs(result) do
            if rawget(item,key)==nil then result[key] = nil end
        end
    end
    copyActive[item] = nil
    -- Detachment already visited and validated every raw descendant. Seal
    -- pure children here so finish only visits the still-mutable envelope
    -- and generated fields. Managed-containing branches stay mutable until
    -- finish; the actual managed handle is never frozen or granted.
    if depth>0 and copySeal~=false and not managed then
        table.freeze(result)
        immutableOwned[result]=statsGrant(startRemaining-copyRemaining+1,height)
    end
    return result,height,managed
end
local function copy(value: any, mutableRoot: boolean?, sealChildren: boolean?, hint: any?): any
    -- A copy stopped by a failed check leaves no state behind for the next one.
    table.clear(copyActive)
    copyRemaining = 131072
    copyMutableRoot,copySeal = mutableRoot,sealChildren
    return (copyVisit(value,0,hint))
end

-- Finalize only detached construction results, after all kind/style/drag and
-- surface edits. The copied inputs already passed their admission bounds.
-- Generated fields contribute to cached output cost, so later parent copies
-- account for them too, without retroactively changing input-copy boundaries.
local function finishVisit(item: any): (number, number, boolean)
    if type(item)~="table" then return 1,0,false end
    local held=heldOwned[item]
    if held~=nil then
        local work=grantWork(held) :: number
        local height=if type(held)=="number" then (held :: number)%256 else (held :: OwnedStats).height
        return work,height,true
    end
    local grant=immutableOwned[item]
    if grant~=nil then
        if type(grant)=="number" then
            local packed=grant :: number
            local height=packed%256
            return (packed-height)/256,height,false
        end
        local stats=grant :: OwnedStats
        return stats.work,stats.height,false
    end
    if isManagedNode(item) then return 1,0,true end
    local work,height,managed=1,0,false
    for _,child in pairs(item) do
        local childWork,childHeight,childManaged=finishVisit(child)
        work+=childWork;height=math.max(height,childHeight+1);managed=managed or childManaged
    end
    table.freeze(item)
    -- A frozen envelope containing a mutable virtual handle is not a pure
    -- immutable subtree. Revisit that branch when composing future views.
    if managed then heldOwned[item]=statsGrant(work,height) else immutableOwned[item]=statsGrant(work,height) end
    return work,height,managed
end
local function finish(value: any): any
    finishVisit(value)
    return value
end

-- A root this package froze, with no live virtual handle anywhere below it,
-- can never change. Core may then keep the tree it already built from it.
helpers.trust(function(root: any): boolean return immutableOwned[root]~=nil end)

-- Work of a private props copy whose nested tables are all owned immutable,
-- held (finished, holding live handles) or live handles.
local function sourceWork(source: any): number?
    local work = 1
    for _, child in pairs(source) do
        if type(child)=="table" then
            local nested = resultWork(child)
            if nested==nil then return nil end
            work += nested
        else
            work += 1
        end
    end
    return work
end

local function style(value: any, path: string)
    if value==nil then return end
    fields(value,styleFields,path)
    if value.padding~=nil then fields(value.padding,insetFields,path..".padding") end
    if value.text_shadow~=nil then
        fields(value.text_shadow,{offset_x=true,offset_y=true,color=true},path..".text_shadow")
    end
end

local function compose(base: any?, override: any?): any
    style(base,"base style")
    style(override,"override style")
    local result = if base==nil then {} else copy(base,true)
    if override~=nil then
        local replacement = copy(override)
        for key, value in pairs(replacement) do
            if key=="padding" and result.padding~=nil then
                local padding=table.clone(result.padding)
                for edge, length in pairs(value :: {[string]: any}) do padding[edge] = length end
                result.padding=padding
            else
                result[key] = value
            end
        end
    end
    return result
end

-- Defaults are privately frozen once per kit. Retain unchanged immutable
-- values; only the merged envelope and an overridden padding record are new.
local function mergeOwnedStyle(base: any?, override: any?): any
    if base==nil then return override end
    if override==nil then return base end
    local result = table.clone(base)
    if override~=nil then
        for key, value in pairs(override) do
            if key=="padding" and result.padding~=nil then
                local padding=table.clone(result.padding)
                for edge, length in pairs(value :: {[string]: any}) do padding[edge] = length end
                result.padding=padding
            else
                result[key] = value
            end
        end
    end
    return result
end

local function identifier(instanceId: string, role: string): string
    assert(type(instanceId)=="string" and string.find(instanceId,"%S")~=nil,
        "UI_COMPONENT_ID: a non-empty stable instance ID is required")
    assert(type(role)=="string" and string.find(role,"%S")~=nil,
        "UI_COMPONENT_ID: a non-empty stable role is required")
    -- Escape role delimiters so id('a','b/c') differs from id(id('a','b'),'c').
    local escaped = string.gsub(string.gsub(role,"%%","%%25"),"/","%%2F")
    return instanceId.."/"..escaped
end

local function finite(value: any, label: string): number
    assert(type(value)=="number" and value==value and math.abs(value)<math.huge,
        "UI_SLIDER_NUMBER: "..label.." must be finite")
    return value
end

local function sliderRect(value: any, label: string): any
    fields(value,rectFields,label)
    local result = {}
    for _, key in ipairs({"x","y","width","height"}) do
        result[key] = finite(value[key],label.."."..key)
    end
    assert(result.width>0 and result.height>0,"UI_SLIDER_RECT: "..label.." must have positive width and height")
    assert(math.abs(result.x+result.width)<math.huge and math.abs(result.y+result.height)<math.huge,
        "UI_SLIDER_RECT: "..label.." bounds must be finite")
    return result
end

-- Explicit, pure geometry plans. The solver never publishes UI, measures text,
-- mutates authored nodes, changes styles, or advances simulation/input state.
local layoutOptionFields: Fields = {space=true,variants=true}
local layoutVariantFields: Fields = {name=true,minAspect=true,layout=true,values=true}
local layoutNodeFields: Fields = {id=true,kind=true,size=true,grow=true,padding=true,gap=true,columns=true,children=true}
local layoutViewportFields: Fields = {aspect=true, revision=true, safeInsets=true, safeBounds=true, safeRect=true}
local layoutBoundsFields: Fields = {left=true,top=true,width=true,height=true}
type LayoutAllocatedBounds = {left: number,top: number,right: number,bottom: number,epsilonX: number,epsilonY: number}

local function layoutFields(value: any, allowed: Fields, path: string)
    assert(type(value)=="table", "UI_LAYOUT_PROPS: "..path.." must be a table")
    assert(getmetatable(value)==nil,"UI_LAYOUT_PROPS: "..path.." must be a plain table without metatables")
    for key in pairs(value) do
        assert(type(key)=="string" and allowed[key],
            "UI_LAYOUT_PROP: unknown "..path.." field "..tostring(key).."; use explicit slot/row/column/grid plans, then pass resolved.rect(id) or resolved.viewport(id) to constructors")
    end
end

local function layoutNumber(value: any, label: string): number
    assert(type(value)=="number" and value==value and math.abs(value)<math.huge,
        "UI_LAYOUT_NUMBER: "..label.." must be finite")
    return value
end

local function layoutArray(value: any, path: string): number
    assert(type(value)=="table", "UI_LAYOUT_ARRAY: "..path.." must be a non-empty dense array")
    assert(getmetatable(value)==nil,"UI_LAYOUT_ARRAY: "..path.." must be a plain dense array without metatables")
    local count, maximum = 0, 0
    for key in pairs(value) do
        assert(type(key)=="number" and key>=1 and key%1==0 and key<=4096,
            "UI_LAYOUT_ARRAY: "..path.." must use consecutive integer keys starting at 1 (at most 4096 entries)")
        count += 1
        maximum = math.max(maximum,key)
    end
    assert(count>0 and count==maximum,"UI_LAYOUT_ARRAY: "..path.." must be a non-empty dense array without holes")
    return count
end

local function layoutIdentifier(value: any, label: string): string
    assert(type(value)=="string" and string.find(value,"%S")~=nil,
        "UI_LAYOUT_ID: "..label.." must be a nonblank string")
    return value
end

-- Values are portable author data, copied independently of layout structure.
-- Shared references are permitted; active recursion cycles are not.
local function layoutCopier(): (any) -> any
    local active: {[any]: boolean} = {}
    local remaining = 131072
    local function visit(value: any, depth: number): any
        remaining -= 1
        assert(remaining>=0 and depth<=32,"UI_LAYOUT_COPY: values exceed copy limits (depth 32, work 131072)")
        local kind = type(value)
        if kind~="table" then
            assert(kind=="nil" or kind=="string" or kind=="boolean" or kind=="number",
                "UI_LAYOUT_COPY: values must contain portable data, not functions or engine objects")
            if kind=="number" then layoutNumber(value,"values number") end
            return value
        end
        assert(getmetatable(value)==nil,"UI_LAYOUT_COPY: values must be plain portable tables without metatables")
        assert(not active[value],"UI_LAYOUT_COPY: cyclic values are not portable")
        active[value] = true
        local result: any = {}
        for key, child in pairs(value) do
            assert(type(key)=="string" or (type(key)=="number" and key==key and math.abs(key)<math.huge),
                "UI_LAYOUT_COPY: values keys must be strings or finite numbers")
            remaining -= 1
            assert(remaining>=0,"UI_LAYOUT_COPY: values exceed copy work limit 131072")
            result[key] = visit(child,depth+1)
        end
        active[value] = nil
        return result
    end
    return function(value: any): any return visit(value,0) end
end

local function responsiveLayout(options: any): any
    layoutFields(options,layoutOptionFields,"createResponsiveLayout")
    local space = if options.space==nil then "stage" else options.space
    assert(space=="stage" or space=="scroll","UI_LAYOUT_SPACE: space must be stage or scroll")
    layoutArray(options.variants,"variants")
    local snapshots: {any} = {}
    local names: {[string]: boolean} = {}
    local active: {[any]: boolean} = {}
    local nodeCount, previousAspect = 0, -1
    local cloneValues = layoutCopier()
    local function nodeSnapshot(node: any, ids: {[string]: boolean}, depth: number, parentKind: string?): any
        assert(depth<=32,"UI_LAYOUT_LIMIT: layout depth must not exceed 32")
        nodeCount += 1
        assert(nodeCount<=4096,"UI_LAYOUT_LIMIT: all variants together must not exceed 4096 layout nodes")
        layoutFields(node,layoutNodeFields,"layout node")
        assert(getmetatable(node)==nil,"UI_LAYOUT_PROPS: layout nodes must be plain tables")
        assert(not active[node],"UI_LAYOUT_CYCLE: layout children contain a cycle")
        active[node] = true
        local id = layoutIdentifier(node.id,"node id")
        assert(not ids[id],"UI_LAYOUT_DUPLICATE_ID: node id "..id.." occurs twice in one variant")
        ids[id] = true
        local kind = node.kind
        assert(kind=="slot" or kind=="row" or kind=="column" or kind=="grid",
            "UI_LAYOUT_KIND: "..id.." kind must be slot, row, column or grid")
        assert(node.size==nil or node.grow==nil,"UI_LAYOUT_FLEX: "..id.." cannot specify both size and grow")
        assert(parentKind~=nil or (node.size==nil and node.grow==nil),
            "UI_LAYOUT_FLEX: root size/grow are not used; pass resolve(viewport,bounds) to size the root")
        assert(parentKind~="grid" or (node.size==nil and node.grow==nil),
            "UI_LAYOUT_FLEX: direct grid children use equal cells and cannot specify size/grow")
        local snapshot: any = {id=id,kind=kind}
        if node.size~=nil then
            snapshot.size = layoutNumber(node.size,id..".size")
            assert(snapshot.size>0,"UI_LAYOUT_FLEX: size must be positive")
        elseif node.grow~=nil then
            snapshot.grow = layoutNumber(node.grow,id..".grow")
            assert(snapshot.grow>0,"UI_LAYOUT_FLEX: grow must be positive")
        end
        if kind=="slot" then
            assert(node.children==nil and node.padding==nil and node.gap==nil and node.columns==nil,
                "UI_LAYOUT_SLOT: slots cannot have children, padding, gap or columns; use a container")
        else
            snapshot.padding = {left=0,top=0,right=0,bottom=0}
            if node.padding~=nil then
                layoutFields(node.padding,insetFields,id..".padding")
                for edge in pairs(insetFields) do
                    if node.padding[edge]~=nil then
                        local length = layoutNumber(node.padding[edge],id..".padding."..edge)
                        assert(length>=0,"UI_LAYOUT_PADDING: padding edges must be non-negative")
                        snapshot.padding[edge] = length
                    end
                end
            end
            snapshot.gap = if node.gap==nil then 0 else layoutNumber(node.gap,id..".gap")
            assert(snapshot.gap>=0,"UI_LAYOUT_GAP: gap must be non-negative")
            if kind=="grid" then
                local columns = layoutNumber(node.columns,id..".columns")
                assert(columns>=1 and columns%1==0 and columns<=256,
                    "UI_LAYOUT_COLUMNS: grid columns must be an integer in 1..256 (declared columns remain reserved)")
                snapshot.columns = columns
            else
                assert(node.columns==nil,"UI_LAYOUT_COLUMNS: only grid containers accept columns")
            end
            layoutArray(node.children,id..".children")
            snapshot.children = {}
            for _, child in ipairs(node.children) do
                table.insert(snapshot.children,nodeSnapshot(child,ids,depth+1,kind))
            end
        end
        active[node] = nil
        return snapshot
    end
    for index, variant in ipairs(options.variants) do
        layoutFields(variant,layoutVariantFields,"variants["..index.."]")
        local name = layoutIdentifier(variant.name,"variant name")
        assert(not names[name],"UI_LAYOUT_VARIANT: variant names must be unique")
        names[name] = true
        local minimum = layoutNumber(variant.minAspect,name..".minAspect")
        assert(minimum>=0 and minimum>previousAspect and (index~=1 or minimum==0),
            "UI_LAYOUT_VARIANT: variants must be strictly ascending by minAspect, with the first exactly 0")
        previousAspect = minimum
        assert(variant.values~=nil,"UI_LAYOUT_VALUES: each variant requires values; use values={} when no style/content values are needed")
        table.insert(snapshots,{name=name,minAspect=minimum,
            layout=nodeSnapshot(variant.layout,{},1,nil),values=cloneValues(variant.values)})
    end
    local model: any = {}
    model.resolve = function(viewport: any, bounds: any?): any
        layoutFields(viewport,layoutViewportFields,"resolve viewport")
        local aspect = layoutNumber(viewport.aspect,"viewport.aspect")
        assert(aspect>0,"UI_LAYOUT_VIEWPORT: viewport.aspect must be positive; pass api.ui.getViewport()")
        local area = if bounds==nil then {left=0,top=0,width=100,height=100} else bounds
        layoutFields(area,layoutBoundsFields,"resolve bounds")
        local left, top = layoutNumber(area.left,"bounds.left"), layoutNumber(area.top,"bounds.top")
        local width, height = layoutNumber(area.width,"bounds.width"), layoutNumber(area.height,"bounds.height")
        assert(left>=0 and top>=0 and width>0 and height>0,
            "UI_LAYOUT_BOUNDS: bounds require non-negative left/top and positive width/height")
        local right, bottom = layoutNumber(left+width,"bounds right"), layoutNumber(top+height,"bounds bottom")
        assert(right>left and bottom>top,"UI_LAYOUT_BOUNDS: bounds are too small to represent at this origin")
        assert(space=="scroll" or (right<=100 and bottom<=100),
            "UI_LAYOUT_BOUNDS: stage bounds must stay in 0..100; use space='scroll' for scroll content")
        local chosen = snapshots[1]
        for _, candidate in ipairs(snapshots) do
            if candidate.minAspect<=aspect then chosen = candidate else break end
        end
        local areas: {[string]: any} = {}
        local function solve(node: any, x: number, y: number, w: number, h: number, parent: LayoutAllocatedBounds?)
            layoutNumber(x,node.id..".left");layoutNumber(y,node.id..".top")
            layoutNumber(w,node.id..".width");layoutNumber(h,node.id..".height")
            local edgeRight = layoutNumber(x+w,node.id.." right")
            local edgeBottom = layoutNumber(y+h,node.id.." bottom")
            if parent~=nil then
                -- Only repair accumulated IEEE-754 roundoff against already
                -- allocated edges. Meaningful overflow still fails; this does
                -- not shrink authored sizes or loosen the Core rect validator.
                assert(x>=parent.left-parent.epsilonX and y>=parent.top-parent.epsilonY
                    and edgeRight<=parent.right+parent.epsilonX and edgeBottom<=parent.bottom+parent.epsilonY,
                    "UI_LAYOUT_OVERFLOW: "..node.id.." exceeds its allocated container bounds")
                x = math.clamp(x,parent.left,parent.right)
                y = math.clamp(y,parent.top,parent.bottom)
                edgeRight = math.clamp(edgeRight,parent.left,parent.right)
                edgeBottom = math.clamp(edgeBottom,parent.top,parent.bottom)
                w = edgeRight-x
                h = edgeBottom-y
            end
            assert(x>=0 and y>=0 and w>0 and h>0,
                "UI_LAYOUT_OVERFLOW: "..node.id.." has no positive layout area; reduce fixed sizes, padding or gaps")
            areas[node.id] = {left=x,top=y,width=w,height=h}
            if node.kind=="slot" then return end
            local padding = node.padding
            local innerX, innerY = x+padding.left, y+padding.top
            local innerRight, innerBottom = edgeRight-padding.right, edgeBottom-padding.bottom
            local innerW, innerH = innerRight-innerX, innerBottom-innerY
            layoutNumber(innerX,node.id.." inner left");layoutNumber(innerY,node.id.." inner top")
            layoutNumber(innerW,node.id.." inner width");layoutNumber(innerH,node.id.." inner height")
            assert(innerW>0 and innerH>0,"UI_LAYOUT_OVERFLOW: "..node.id.." padding leaves no positive content area")
            local children: {any} = node.children
            local count = #children
            local roundoff = count*8*2.220446049250313e-16
            local childBounds = {left=innerX,top=innerY,right=innerRight,bottom=innerBottom,
                epsilonX=math.max(math.abs(innerX),math.abs(innerRight))*roundoff,
                epsilonY=math.max(math.abs(innerY),math.abs(innerBottom))*roundoff}
            if node.kind=="grid" then
                local columns, rows = node.columns, math.ceil(count/node.columns)
                local cellW = layoutNumber((innerW-node.gap*(columns-1))/columns,node.id.." grid cell width")
                local cellH = layoutNumber((innerH-node.gap*(rows-1))/rows,node.id.." grid cell height")
                assert(cellW>0 and cellH>0,"UI_LAYOUT_OVERFLOW: "..node.id.." grid gaps leave no positive cells")
                for index, child in ipairs(children) do
                    local column, row = (index-1)%columns, math.floor((index-1)/columns)
                    local childX, childY = innerX+column*(cellW+node.gap), innerY+row*(cellH+node.gap)
                    local childRight = if column==columns-1 then innerRight else childX+cellW
                    local childBottom = if row==rows-1 then innerBottom else childY+cellH
                    solve(child,childX,childY,childRight-childX,childBottom-childY,childBounds)
                end
            else
                local horizontal = node.kind=="row"
                local availableLength = layoutNumber((if horizontal then innerW else innerH)-node.gap*(count-1),node.id.." available length")
                local fixed, weight = 0, 0
                for _, child in ipairs(children) do
                    if child.size~=nil then fixed += child.size else weight += child.grow or 1 end
                end
                layoutNumber(fixed,node.id.." fixed size sum");layoutNumber(weight,node.id.." grow weight sum")
                local remainder = layoutNumber(availableLength-fixed,node.id.." remaining length")
                -- Budget precision depends on this axis's lengths, not its
                -- origin or the cross axis. Tiny valid bounds must not hide
                -- meaningful overflow behind a stage-sized tolerance.
                local budgetTolerance = math.max(math.abs(availableLength),math.abs(fixed))*roundoff
                if remainder<0 and remainder>=-budgetTolerance then remainder=0 end
                assert(remainder>=0 and (weight==0 or remainder>0),
                    "UI_LAYOUT_OVERFLOW: "..node.id.." fixed sizes and gaps exceed the available axis or leave zero area for grow children")
                local origin = if horizontal then innerX else innerY
                local usedFixed, usedWeight = 0, 0
                for index, child in ipairs(children) do
                    -- Allocate cumulative spans, rather than repeatedly adding
                    -- fractional widths. The final grow edge conserves space.
                    local childStart = origin+usedFixed+node.gap*(index-1)
                        +(if weight==0 then 0 else remainder*(usedWeight/weight))
                    if child.size~=nil then usedFixed+=child.size else usedWeight+=child.grow or 1 end
                    local childEnd = origin+usedFixed+node.gap*(index-1)
                        +(if weight==0 then 0 else remainder*(usedWeight/weight))
                    local length = layoutNumber(childEnd-childStart,node.id.." child length")
                    if horizontal then solve(child,childStart,innerY,length,innerH,childBounds)
                    else solve(child,innerX,childStart,innerW,length,childBounds) end
                end
            end
        end
        solve(chosen.layout,left,top,width,height,nil)
        local resolved: any = {variant=chosen.name,values=layoutCopier()(chosen.values)}
        local function find(id: string): any
            layoutIdentifier(id,"resolved region id")
            local region = areas[id]
            assert(region~=nil,"UI_LAYOUT_ID: no region named "..id.." in variant "..chosen.name)
            return region
        end
        resolved.viewport = function(id: string): any
            local region = find(id)
            return {left=region.left,top=region.top,width=region.width,height=region.height}
        end
        resolved.rect = function(id: string): any
            local region = find(id)
            return {x=region.left,y=if space=="stage" then 100-(region.top+region.height) else region.top,
                width=region.width,height=region.height}
        end
        return resolved
    end
    return model
end

local function makeKit(theme: any?): any
    if theme~=nil then
        fields(theme,themeFields,"theme")
        for key, value in pairs(theme) do style(value,"theme."..tostring(key)) end
    end
    local defaults = if theme==nil then {} else finish(copy(theme))
    local kit: any = {}
    kit.createResponsiveLayout = function(options: any): any available();return responsiveLayout(options) end
    -- An identical construction returns the previous frozen node for its id,
    -- so a UI rebuilt in every update allocates, copies and republishes
    -- nothing for its unchanged parts. A changed one is built anew, sharing
    -- every unchanged table (a style, a colour, a padding) with the previous
    -- node: text that moves every update copies only its new rectangle.
    -- Nodes are remembered weakly: the published tree keeps them, and nothing
    -- the author dropped is retained. A node holding a live virtual handle
    -- comes back only for the very same handle (rawequal), which the scroll
    -- helper returns again for an identical virtualList/virtualGrid call.
    local memos: {[string]: any} = setmetatable({}, {__mode="v"}) :: any
    -- A node that is its props' copy plus `kind` is its own source; others
    -- keep the copy they were built from, and its work, here.
    local sources: {[any]: any} = setmetatable({}, {__mode="k"}) :: any
    local works: {[any]: number} = setmetatable({}, {__mode="k"}) :: any
    -- build(props, hint, previous) returns the node and the private copy of
    -- props it was built from: nil when the node is that copy plus `kind`,
    -- false when the node also holds what props inherit through a metatable,
    -- which a later comparison of raw props cannot see (not remembered).
    local function memo(kind: string, build: (any, any, any) -> (any, any)): (any) -> any
        return function(props: any): any
            local id = if type(props)=="table" and getmetatable(props)==nil then rawget(props,"id") else nil
            if type(id)~="string" then return (build(props,nil,nil)) end
            local previous = memos[id]
            local hint = nil
            if previous~=nil and previous.kind==kind then
                local source = sources[previous]
                if source~=nil then
                    if within(props,source,0)==works[previous] then return previous end
                    hint = source
                else
                    local work = resultWork(previous)
                    if work~=nil and within(props,previous,0)==work-1 then return previous end
                    hint = previous
                end
            else
                previous = nil
            end
            local node, source = build(props,hint,previous)
            if source==false or (immutableOwned[node]==nil and heldOwned[node]==nil) then return node end
            if source==nil then
                memos[id] = node
            else
                local work = sourceWork(source)
                if work~=nil then
                    memos[id] = node
                    sources[node] = source
                    works[node] = work
                end
            end
            return node
        end
    end
    -- Returns the node and what memo keeps to compare later props with (see memo).
    local function leaf(kind: string, props: any, hint: any?, previous: any?): (any, any)
        available()
        fields(props,leafFields[kind],kind)
        style(props.style,kind..".style")
        local node = copy(props,true,nil,hint)
        local authored = node.style
        node.kind = kind
        if defaults[kind]~=nil or props.style~=nil then
            if getmetatable(props)==nil and (props.style==nil or getmetatable(props.style)==nil) then
                -- The same authored style over the same defaults: the style merged last time.
                node.style = if previous~=nil and rawequal(authored,rawget(hint,"style")) then previous.style
                    else mergeOwnedStyle(defaults[kind],node.style)
            else
                -- A root metatable may supply inherited style. copy(props)
                -- intentionally contains raw fields only, so retain compose.
                node.style = compose(defaults[kind],props.style)
                return node, false
            end
        end
        if rawequal(node.style,authored) then return node, nil end
        local source = table.clone(node)
        source.kind = nil
        source.style = authored
        return node, source
    end
    local function leafKind(kind: string): (any) -> any
        return memo(kind,function(props: any, hint: any, previous: any): (any, any)
            local node, source = leaf(kind,props,hint,previous)
            return finish(node), source
        end)
    end
    kit.textInput = leafKind("text_input")
    kit.inputRegion = leafKind("input_region")
    kit.text = leafKind("text")
    kit.button = leafKind("button")
    kit.slider = leafKind("slider")
    -- The official control owns numeric/gesture state, while the host owns
    -- hit testing in the fully projected/clipped stage or scroll space.
    -- view remains pure so virtual materialization never advances interaction.
    kit.createSlider = function(options: any): any
        available()
        fields(options,sliderOptions,"createSlider")
        identifier(options.id,"control")
        assert(#options.id<=1024,"UI_SLIDER_ID: id must be at most 1024 UTF-8 bytes")
        local id = options.id
        local minimum = if options.min==nil then 0 else finite(options.min,"min")
        local maximum = if options.max==nil then 1 else finite(options.max,"max")
        assert(maximum>minimum and maximum-minimum<math.huge,
            "UI_SLIDER_RANGE: max must exceed min with a finite range")
        local step = if options.step==nil then nil else finite(options.step,"step")
        assert(step==nil or step>0,"UI_SLIDER_STEP: step must be positive")
        local axis = if options.axis==nil then "horizontal" else options.axis
        assert(axis=="horizontal" or axis=="vertical","UI_SLIDER_AXIS: axis must be horizontal or vertical")
        assert(options.reverse==nil or type(options.reverse)=="boolean","UI_SLIDER_REVERSE: reverse must be boolean")
        local reverse = options.reverse==true
        local function normalize(candidate: any): number
            local number = math.clamp(finite(candidate,"value"),minimum,maximum)
            local stepSize = step
            -- A non-divisible step still permits both exact endpoints.
            if number==minimum or number==maximum or stepSize==nil then return number end
            local steps = (number-minimum)/stepSize
            -- Beyond integer precision a step is smaller than the representable
            -- value interval; preserving the value also avoids overflow.
            if steps<4503599627370496 then
                number = math.clamp(minimum+math.floor(steps+0.5)*stepSize,minimum,maximum)
            end
            return number
        end
        local value = normalize(options.value)
        local dragging, blocked = false, false
        local control: any = {}
        control.getValue = function(): number return value end
        control.setValue = function(candidate: number)
            value = normalize(candidate)
            dragging = false
            blocked = true
        end
        control.cancel = function()
            dragging = false
            blocked = true
        end
        control.view = function(props: any): any
            available()
            fields(props,sliderViewFields,"createSlider.view")
            local rect = sliderRect(props.rect,"createSlider.view.rect")
            local track = if props.trackRect==nil then copy(rect) else sliderRect(props.trackRect,"createSlider.view.trackRect")
            local padding = if props.hitPadding==nil then 0.65 else finite(props.hitPadding,"hitPadding")
            assert(padding>=0,"UI_SLIDER_PADDING: hitPadding must be non-negative")
            assert(props.enabled==nil or type(props.enabled)=="boolean","UI_SLIDER_ENABLED: enabled must be boolean")
            local action = if props.action==nil then id else props.action
            assert(type(action)=="string" and string.find(action,"%S")~=nil,"UI_SLIDER_ACTION: action must be a non-empty string")
            local x, y = math.min(rect.x,track.x-padding), math.min(rect.y,track.y-padding)
            local hitRect = {x=x,y=y,
                width=math.max(rect.x+rect.width,track.x+track.width+padding)-x,
                height=math.max(rect.y+rect.height,track.y+track.height+padding)-y}
            finite(hitRect.x,"hit_rect.x");finite(hitRect.y,"hit_rect.y")
            finite(hitRect.width,"hit_rect.width");finite(hitRect.height,"hit_rect.height")
            local node = (leaf("slider",{id=id,text=props.text,action=action,rect=rect,style=props.style}))
            node.drag = {axis=axis,reverse=reverse,track_rect=track,hit_rect=hitRect,enabled=props.enabled~=false}
            return finish(node)
        end
        control.update = function(input: any): any
            assert(type(input)=="table",
                "UI_SLIDER_INPUT: pass api.input to control.update once in Game.update")
            local getInteraction: (string) -> any = input.getSliderInteraction
            assert(type(getInteraction)=="function",
                "UI_SLIDER_INPUT: pass api.input to control.update once in Game.update")
            local before = value
            local started, released, cancelled = false, false, false
            local interaction = getInteraction(id)
            if interaction~=nil then
                assert(type(interaction)=="table","UI_SLIDER_INTERACTION: interaction must be a table")
                local phase = interaction.phase
                assert(phase=="start" or phase=="drag" or phase=="end" or phase=="cancel",
                    "UI_SLIDER_INTERACTION: unsupported interaction phase")
                if phase=="start" then
                    blocked = false
                    dragging = true
                    started = true
                end
                if phase=="cancel" then
                    cancelled = dragging and not blocked
                    dragging = false
                    blocked = true
                elseif not blocked and dragging then
                    local ratio = finite(interaction.ratio,"interaction.ratio")
                    assert(ratio>=0 and ratio<=1,"UI_SLIDER_INTERACTION: ratio must be in 0..1")
                    -- The host already applied axis/reverse in projected space.
                    value = normalize(if ratio==1 then maximum else minimum+(maximum-minimum)*ratio)
                    if phase=="end" then dragging = false; released = true end
                end
            end
            return {value=value,changed=value~=before,dragging=dragging,
                started=started,released=released,cancelled=cancelled}
        end
        return control
    end
    kit.combobox = leafKind("combobox")
    kit.panel = leafKind("panel")
    kit.image = leafKind("image")
    kit.imageBatch = memo("image_batch",function(props: any, hint: any, previous: any): (any, any)
        available()
        fields(props,leafFields.image_batch,"imageBatch")
        assert(props.pixel_snap==nil or type(props.pixel_snap)=="boolean","UI_IMAGE_BATCH_PIXEL_SNAP: pixel_snap must be a boolean")
        assert((props.quads~=nil)~=(props.content~=nil),"UI_IMAGE_BATCH_CONTENT: choose quads or retained content")
        if props.content~=nil then
            assert(type(props.content)=="string" and props.content~="","UI_IMAGE_BATCH_CONTENT: stable resource id required")
            if props.transform~=nil then fields(props.transform,{a=true,b=true,c=true,d=true,tx=true,ty=true},"imageBatch.transform") end
        else
            assert(props.transform==nil,"UI_IMAGE_BATCH_TRANSFORM: transform requires retained content")
            dense(props.quads,"imageBatch.quads")
            for _,quad in ipairs(props.quads) do
                fields(quad,{asset=true,rect=true,source=true,opacity=true,tint=true,transform=true},"imageBatch.quad")
                fields(quad.rect,rectFields,"imageBatch.quad.rect")
                if quad.source~=nil then fields(quad.source,rectFields,"imageBatch.quad.source") end
                if quad.transform~=nil then fields(quad.transform,{a=true,b=true,c=true,d=true,tx=true,ty=true},"imageBatch.quad.transform") end
            end
        end
        local node, source = leaf("image_batch",props,hint,previous)
        return finish(node), source
    end)
    kit.component = memo("component",function(props: any, hint: any): (any, any)
        available()
        fields(props,componentFields,"component")
        if props.children~=nil then dense(props.children,"component.children") end
        local source = copy(props,nil,nil,hint)
        local node = table.clone(source)
        node.kind = "component"
        node.surface = nil
        local children: any = node.children or {}
        if props.surface~=nil then
            local surface = props.surface
            assert(type(surface)=="table" and (surface.kind=="panel" or surface.kind=="image"),
                "UI_COMPONENT_SURFACE: surface.kind must be panel or image")
            fields(surface,surfaceFields[surface.kind],"surface")
            local surfaceProps: any = copy(surface,true)
            surfaceProps.kind = nil
            surfaceProps.id = identifier(props.id,"surface")
            surfaceProps.background_for = {component=props.id}
            for key in pairs(placement) do surfaceProps[key] = copy(props[key]) end
            -- The node gets its own array; the copy of props keeps the
            -- authored children, finished so memo can compare with it.
            if rawequal(children,source.children) then
                if immutableOwned[children]==nil then finish(children) end
                children=table.clone(children)
            end
            table.insert(children,1,finish(leaf(surface.kind,surfaceProps)))
        end
        node.children = if #children>0 then children else nil
        return finish(node), source
    end)
    kit.screen = memo("screen",function(props: any, hint: any): (any, any)
        available()
        fields(props,screenFields,"screen")
        dense(props.children,"screen.children")
        local node = copy(props,true,nil,hint)
        node.kind = "screen"
        return finish(node), nil
    end)
    -- Forward the original helper options, including renderItem/key functions.
    -- These helpers own registration, materialization and live node identity;
    -- portable-data copying here would break their established lifecycle.
    kit.scrollView = memo("scroll_view",function(props: any, hint: any): (any, any)
        available()
        fields(props,scrollFields,"scrollView")
        local source = copy(props,nil,nil,hint)
        -- Content holding a live handle stays mutable in the copy; finish it
        -- so memo can compare with it.
        if type(source.content)=="table" and immutableOwned[source.content]==nil then finish(source.content) end
        return finish(copy(helpers.scrollView(source))), source
    end)
    kit.virtualList = function(options: any): any
        available()
        fields(options,virtualFields,"virtualList")
        return helpers.virtualList(options)
    end
    kit.virtualGrid = function(options: any): any
        available()
        fields(options,virtualGridFields,"virtualGrid")
        return helpers.virtualGrid(options)
    end
    kit.id = function(instanceId: string, role: string): string available(); return identifier(instanceId,role) end
    kit.composeStyle = function(base: any?, override: any?): any available(); return finish(compose(base,override)) end
    return kit
end

-- The module is a real unthemed kit, so discovery names are callable directly.
-- Building this kit does not bypass declaration guards on its methods.
local components = makeKit(nil)
components.info = function(): any
    local result = copy(metadata,nil,false)
    result.declared = declared
    return result
end
components.create = function(theme: any?): any
    available()
    return makeKit(theme)
end
return components
