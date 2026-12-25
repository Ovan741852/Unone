--!strict
-- Bones for UI artwork: reads skeleton JSON (bones, slots, skins with region
-- attachments, animations) and writes ordinary image_batch quads. No clock, no
-- renderer, no state between calls: the same pose always gives the same quads.
local table, math, string = table, math, string
local assert, type, pairs, ipairs, error, tonumber, tostring = assert, type, pairs, ipairs, error, tonumber, tostring
local metadata: any, declared: boolean = ...
type Key = { [number]: number }
type Channel = { size: number, times: { number }, values: { Key }, curves: { any } }
type Bone = { name: string, parent: number, x: number, y: number, rotation: number, sx: number, sy: number, hx: number, hy: number, free: boolean }
type Slot = { name: string, bone: number, attachment: string?, color: Key }
type Clip = { duration: number, bones: { [number]: { [string]: Channel } }, slots: { [number]: any }, order: any, events: { any } }
local rad = math.pi / 180
local UNIT = table.freeze({ x = 0, y = 0, width = 1, height = 1 })
local function finite(n: any): boolean
    return type(n) == "number" and n == n and math.abs(n) < math.huge
end
local function number(value: any, default: number, where: string): number
    if value == nil then return default end
    if not finite(value) then error("SKELETON_DATA_INVALID: " .. where .. " must be a finite number", 0) end
    return value
end
local function unsupported(what: string): never
    error("SKELETON_UNSUPPORTED: " .. what .. "; region attachments moved by bones are supported, see docs/skeleton-animation.md", 0)
end
local function color(hex: any, where: string): Key
    if hex == nil then return { 1, 1, 1, 1 } end
    local out: Key = { 1, 1, 1, 1 }
    if type(hex) ~= "string" or (#hex ~= 6 and #hex ~= 8) then error("SKELETON_DATA_INVALID: " .. where .. " must be RRGGBB or RRGGBBAA", 0) end
    for i = 1, #hex // 2 do
        local v = tonumber(string.sub(hex, i * 2 - 1, i * 2), 16)
        if v == nil then error("SKELETON_DATA_INVALID: " .. where .. " must be RRGGBB or RRGGBBAA", 0) end
        out[i] = v / 255
    end
    return out
end
-- The keys of one timeline. read(key) gives its numbers. Curves become absolute
-- control points, four numbers for each component: 4.x writes them so, 3.8 writes one normalized curve.
local function channel(keys: any, size: number, where: string, read: (any) -> Key): Channel
    if type(keys) ~= "table" then error("SKELETON_DATA_INVALID: " .. where .. " must be a list of keys", 0) end
    local out: Channel = { size = size, times = {}, values = {}, curves = {} }
    for i, key in ipairs(keys) do
        local time = number(key.time, 0, where .. ".time")
        if i > 1 and time < out.times[i - 1] then error("SKELETON_DATA_INVALID: " .. where .. " keys must be in time order", 0) end
        out.times[i] = time
        out.values[i] = read(key)
    end
    for i = 1, #out.times - 1 do
        local key = keys[i]
        local curve = key.curve
        if curve == nil or curve == "linear" then
            out.curves[i] = false
        elseif curve == "stepped" then
            out.curves[i] = "stepped"
        elseif type(curve) == "number" then
            local points: Key = {}
            local t0, t1 = out.times[i], out.times[i + 1]
            for c = 1, size do
                local v0, v1 = out.values[i][c], out.values[i + 1][c]
                points[c * 4 - 3], points[c * 4 - 2] = t0 + curve * (t1 - t0), v0 + number(key.c2, 0, where .. ".c2") * (v1 - v0)
                points[c * 4 - 1], points[c * 4] = t0 + number(key.c3, 1, where .. ".c3") * (t1 - t0), v0 + number(key.c4, 1, where .. ".c4") * (v1 - v0)
            end
            out.curves[i] = points
        elseif type(curve) == "table" and #curve == size * 4 then
            for _, v in ipairs(curve) do number(v, 0, where .. ".curve") end
            out.curves[i] = curve
        else
            error("SKELETON_DATA_INVALID: " .. where .. ".curve must be \"stepped\" or " .. (size * 4) .. " numbers", 0)
        end
    end
    return out
end
-- Index of the last key at or before time; 0 before the first.
local function find(times: { number }, time: number): number
    local low, high = 1, #times
    while low <= high do
        local middle = (low + high) // 2
        if times[middle] <= time then low = middle + 1 else high = middle - 1 end
    end
    return high
end
local function bezier(time: number, t0: number, v0: number, x1: number, y1: number, x2: number, y2: number, t1: number, v1: number): number
    -- Halve the span a few times, then take the straight line across what is left.
    local low, high, before, after = 0, 1, t0, t1
    for _ = 1, 8 do
        local u = (low + high) / 2
        local w = 1 - u
        local at = w * w * w * t0 + 3 * w * w * u * x1 + 3 * w * u * u * x2 + u * u * u * t1
        if at < time then low, before = u, at else high, after = u, at end
    end
    local u = if after > before then low + (high - low) * (time - before) / (after - before) else high
    local w = 1 - u
    return w * w * w * v0 + 3 * w * w * u * y1 + 3 * w * u * u * y2 + u * u * u * v1
end
local function sample(c: Channel, component: number, time: number, default: number): number
    local i = find(c.times, time)
    if i == 0 then return default end
    local value = c.values[i][component]
    if i == #c.times then return value end
    local curve = c.curves[i]
    if curve == "stepped" then return value end
    local t0, t1, next = c.times[i], c.times[i + 1], c.values[i + 1][component]
    if curve then
        local at = component * 4 - 3
        return bezier(time, t0, value, curve[at], curve[at + 1], curve[at + 2], curve[at + 3], t1, next)
    end
    return if t1 > t0 then value + (next - value) * (time - t0) / (t1 - t0) else next
end
local BONE_TIMELINES: { [string]: { any } } = {
    rotate = { 1, 0 }, translate = { 2, 0 }, translatex = { 1, 0 }, translatey = { 1, 0 }, scale = { 2, 1 },
    scalex = { 1, 1 }, scaley = { 1, 1 }, shear = { 2, 0 }, shearx = { 1, 0 }, sheary = { 1, 0 },
}
local function readBones(data: any): ({ Bone }, { [string]: number })
    local bones: { Bone }, named: { [string]: number } = {}, {}
    for i, b in ipairs(data.bones or {}) do
        local where = "bones[" .. i .. "]"
        if type(b.name) ~= "string" or named[b.name] then error("SKELETON_DATA_INVALID: " .. where .. " needs a name of its own", 0) end
        local parent = 0
        if b.parent ~= nil then parent = named[b.parent] or error("SKELETON_DATA_INVALID: " .. where .. ".parent must be an earlier bone", 0) end
        local inherit = b.inherit or b.transform or "normal"
        if inherit ~= "normal" and inherit ~= "onlyTranslation" then unsupported("bone '" .. b.name .. "' inherit " .. tostring(inherit)) end
        bones[i] = {
            name = b.name, parent = parent, free = inherit == "onlyTranslation",
            x = number(b.x, 0, where .. ".x"), y = number(b.y, 0, where .. ".y"), rotation = number(b.rotation, 0, where .. ".rotation"),
            sx = number(b.scaleX, 1, where .. ".scaleX"), sy = number(b.scaleY, 1, where .. ".scaleY"),
            hx = number(b.shearX, 0, where .. ".shearX"), hy = number(b.shearY, 0, where .. ".shearY"),
        }
        named[b.name] = i
    end
    if #bones == 0 then error("SKELETON_DATA_INVALID: at least one bone is needed", 0) end
    return bones, named
end
local function readClip(clip: any, name: string, bones: { [string]: number }, slots: { [string]: number }): Clip
    local out: Clip = { duration = 0, bones = {}, slots = {}, order = nil, events = {} }
    local function lasts(c: Channel): Channel
        if #c.times > 0 then out.duration = math.max(out.duration, c.times[#c.times]) end
        return c
    end
    for _, kind in ipairs({ "ik", "transform", "path", "physics", "deform", "attachments" }) do
        if type(clip[kind]) == "table" and next(clip[kind]) ~= nil then unsupported("animation '" .. name .. "' has " .. kind .. " timelines") end
    end
    for bone, timelines in pairs(clip.bones or {}) do
        local index = bones[bone] or error("SKELETON_DATA_INVALID: animation '" .. name .. "' moves the unknown bone '" .. tostring(bone) .. "'", 0)
        local channels: { [string]: Channel } = {}
        for kind, keys in pairs(timelines) do
            local spec = BONE_TIMELINES[kind]
            if not spec then unsupported("animation '" .. name .. "' bone timeline " .. tostring(kind)) end
            local where = "animations." .. name .. ".bones." .. bone .. "." .. kind
            local default: number = spec[2]
            channels[kind] = lasts(channel(keys, spec[1], where, function(key)
                if spec[1] == 1 then return { number(if key.value ~= nil then key.value else key.angle, default, where .. ".value") } end
                return { number(key.x, default, where .. ".x"), number(key.y, default, where .. ".y") }
            end))
        end
        out.bones[index] = channels
    end
    for slot, timelines in pairs(clip.slots or {}) do
        local index = slots[slot] or error("SKELETON_DATA_INVALID: animation '" .. name .. "' changes the unknown slot '" .. tostring(slot) .. "'", 0)
        local channels: any = {}
        for kind, keys in pairs(timelines) do
            local where = "animations." .. name .. ".slots." .. slot .. "." .. kind
            if kind == "attachment" then
                local names: { any } = {}
                channels.names = names
                channels.attachment = lasts(channel(keys, 0, where, function(key)
                    table.insert(names, key.name or false)
                    return {}
                end))
            elseif kind == "rgba" or kind == "color" then
                channels.rgba = lasts(channel(keys, 4, where, function(key) return color(key.color, where .. ".color") end))
            elseif kind == "rgb" then
                channels.rgb = lasts(channel(keys, 3, where, function(key) return color(key.color, where .. ".color") end))
            elseif kind == "alpha" then
                channels.alpha = lasts(channel(keys, 1, where, function(key) return { number(key.value, 1, where .. ".value") } end))
            else
                unsupported("animation '" .. name .. "' slot timeline " .. tostring(kind))
            end
        end
        out.slots[index] = channels
    end
    local order = clip.drawOrder or clip.draworder
    if order then
        local count = 0
        for _ in pairs(slots) do count += 1 end
        local orders: { any } = {}
        local times = lasts(channel(order, 0, "animations." .. name .. ".drawOrder", function() return {} end))
        for i, key in ipairs(order) do
            -- offsets move the named slots; the rest keep their order in the places left.
            local result: { [number]: number }, moved: { [number]: boolean } = {}, {}
            for _, o in ipairs(key.offsets or {}) do
                local slot = slots[o.slot] or error("SKELETON_DATA_INVALID: drawOrder names the unknown slot '" .. tostring(o.slot) .. "'", 0)
                local place = slot + number(o.offset, 0, "drawOrder.offset")
                if place < 1 or place > count or place % 1 ~= 0 or result[place] then error("SKELETON_DATA_INVALID: drawOrder offset out of range", 0) end
                result[place] = slot
                moved[slot] = true
            end
            local place = 1
            for slot = 1, count do
                if not moved[slot] then
                    while result[place] do place += 1 end
                    result[place] = slot
                end
            end
            orders[i] = result
        end
        out.order = { times = times, orders = orders }
    end
    for i, e in ipairs(clip.events or {}) do
        local time = number(e.time, 0, "events.time")
        out.events[i] = table.freeze({ name = e.name, time = time, int = e.int, float = e.float, string = e.string })
        out.duration = math.max(out.duration, time)
    end
    return out
end
local function create(data: any, regions: any): any
    assert(declared, "SKELETON_PACKAGE_NOT_DECLARED: declare runtime_packages={['@unone/skeleton']='0.1.0'} in project.unone.json")
    if type(data) ~= "table" or type(regions) ~= "table" then error("SKELETON_DATA_INVALID: expected skeleton data and a table of regions", 0) end
    for _, kind in ipairs({ "ik", "transform", "path", "physics" }) do
        if type(data[kind]) == "table" and #data[kind] > 0 then unsupported(kind .. " constraints") end
    end
    local bones, boneIndex = readBones(data)
    local slots: { Slot }, slotIndex: { [string]: number } = {}, {}
    for i, s in ipairs(data.slots or {}) do
        if type(s.name) ~= "string" or slotIndex[s.name] then error("SKELETON_DATA_INVALID: slots[" .. i .. "] needs a name of its own", 0) end
        if s.blend ~= nil and s.blend ~= "normal" then unsupported("slot '" .. s.name .. "' blend " .. tostring(s.blend)) end
        if s.dark ~= nil then unsupported("slot '" .. s.name .. "' dark colour") end
        slots[i] = {
            name = s.name, attachment = s.attachment, color = color(s.color, "slots[" .. i .. "].color"),
            bone = boneIndex[s.bone] or error("SKELETON_DATA_INVALID: slot '" .. s.name .. "' hangs on the unknown bone '" .. tostring(s.bone) .. "'", 0),
        }
        slotIndex[s.name] = i
    end
    -- skins[name][slot][attachment] = the picture and its placement on the bone, over a unit square
    local skins: { [string]: any } = {}
    local function readSkin(name: string, attachments: any)
        local skin: any = {}
        for slot, list in pairs(attachments or {}) do
            local index = slotIndex[slot] or error("SKELETON_DATA_INVALID: skin '" .. name .. "' names the unknown slot '" .. tostring(slot) .. "'", 0)
            local entries: any = {}
            for key, a in pairs(list) do
                if a.type ~= nil and a.type ~= "region" then unsupported("attachment '" .. tostring(key) .. "' of type " .. tostring(a.type)) end
                if a.sequence ~= nil then unsupported("attachment '" .. tostring(key) .. "' sequence") end
                local picture = a.path or a.name or key
                local region = regions[picture]
                if type(region) ~= "table" or type(region.asset) ~= "string" then
                    error("SKELETON_REGION_MISSING: no region '" .. tostring(picture) .. "' with an asset for attachment '" .. tostring(key) .. "'", 0)
                end
                local where = "attachment '" .. tostring(key) .. "'"
                local source = region.source
                local w = number(if a.width ~= nil then a.width elseif source then source.width else nil, 0, where .. " width") * number(a.scaleX, 1, where .. " scaleX")
                local h = number(if a.height ~= nil then a.height elseif source then source.height else nil, 0, where .. " height") * number(a.scaleY, 1, where .. " scaleY")
                if w == 0 or h == 0 then error("SKELETON_DATA_INVALID: " .. where .. " needs a width and height", 0) end
                local r = number(a.rotation, 0, where .. " rotation") * rad
                local cos, sin = math.cos(r), math.sin(r)
                local ax, bx, ay, by = cos * w, -sin * h, sin * w, cos * h
                entries[key] = {
                    asset = region.asset, source = if source then table.freeze(table.clone(source)) else nil, color = color(a.color, where .. " color"),
                    ax = ax, bx = bx, ay = ay, by = by, x = number(a.x, 0, where .. " x") - (ax + bx) / 2, y = number(a.y, 0, where .. " y") - (ay + by) / 2,
                }
            end
            skin[index] = entries
        end
        skins[name] = skin
    end
    if data.skins and data.skins[1] then
        for _, skin in ipairs(data.skins) do readSkin(skin.name, skin.attachments) end
    else
        for name, attachments in pairs(data.skins or {}) do readSkin(name, attachments) end
    end
    local base = skins.default or {}
    local clips: { [string]: Clip }, durations: { [string]: number } = {}, {}
    for name, clip in pairs(data.animations or {}) do
        clips[name] = readClip(clip, name, boneIndex, slotIndex)
        durations[name] = clips[name].duration
    end
    -- Scratch, written whole by every solve.
    local world: { { number } } = {}
    for i = 1, #bones do world[i] = { 1, 0, 0, 1, 0, 0 } end
    local function clipAt(name: any, time: any, loop: any): (Clip?, number)
        if name == nil then return nil, 0 end
        local clip = clips[name] or error("SKELETON_ANIMATION_UNKNOWN: '" .. tostring(name) .. "'", 0)
        local t = number(time, 0, "pose time")
        if clip.duration <= 0 then return clip, 0 end
        return clip, if loop then t % clip.duration else math.clamp(t, 0, clip.duration)
    end
    local function get(channels: any, kind: string, component: number, time: number, default: number): number
        local c = channels[kind]
        return if c then sample(c, component, time, default) else default
    end
    local function bonePose(clip: Clip?, time: number, i: number): (number, number, number, number, number, number, number)
        local b = bones[i]
        local c = clip and clip.bones[i]
        if not c then return b.x, b.y, b.rotation, b.sx, b.sy, b.hx, b.hy end
        return b.x + get(c, "translate", 1, time, 0) + get(c, "translatex", 1, time, 0), b.y + get(c, "translate", 2, time, 0) + get(c, "translatey", 1, time, 0),
            b.rotation + get(c, "rotate", 1, time, 0),
            b.sx * get(c, "scale", 1, time, 1) * get(c, "scalex", 1, time, 1), b.sy * get(c, "scale", 2, time, 1) * get(c, "scaley", 1, time, 1),
            b.hx + get(c, "shear", 1, time, 0) + get(c, "shearx", 1, time, 0), b.hy + get(c, "shear", 2, time, 0) + get(c, "sheary", 1, time, 0)
    end
    local function solve(pose: any): (Clip?, number)
        local clip, time = clipAt(pose.animation, pose.time, pose.loop)
        local from: Clip?, before = nil, 0
        local mix = 1
        if pose.from then
            from, before = clipAt(pose.from.animation, pose.from.time, pose.from.loop)
            mix = math.clamp(number(pose.mix, 1, "pose mix"), 0, 1)
        end
        for i, bone in ipairs(bones) do
            local x, y, r, sx, sy, hx, hy = bonePose(clip, time, i)
            if mix < 1 then
                local x0, y0, r0, sx0, sy0, hx0, hy0 = bonePose(from, before, i)
                x, y, sx, sy = x0 + (x - x0) * mix, y0 + (y - y0) * mix, sx0 + (sx - sx0) * mix, sy0 + (sy - sy0) * mix
                hx, hy = hx0 + (hx - hx0) * mix, hy0 + (hy - hy0) * mix
                r = r0 + ((r - r0 + 180) % 360 - 180) * mix
            end
            local rx, ry = (r + hx) * rad, (r + 90 + hy) * rad
            local a, b, c, d = math.cos(rx) * sx, math.cos(ry) * sy, math.sin(rx) * sx, math.sin(ry) * sy
            local w = world[i]
            if bone.parent > 0 then
                local p = world[bone.parent]
                w[5], w[6] = p[1] * x + p[2] * y + p[5], p[3] * x + p[4] * y + p[6]
                if not bone.free then a, b, c, d = p[1] * a + p[2] * c, p[1] * b + p[2] * d, p[3] * a + p[4] * c, p[3] * b + p[4] * d end
            else
                w[5], w[6] = x, y
            end
            w[1], w[2], w[3], w[4] = a, b, c, d
        end
        if mix < 0.5 then return from, before end
        return clip, time
    end
    local skeleton: any = { animations = table.freeze(durations) }
    -- Appends the pose to a list of image_batch quads; returns how many.
    function skeleton.draw(out: any, pose: any): number
        local clip, time = solve(pose)
        local X, Y = number(pose.x, 0, "pose x"), number(pose.y, 0, "pose y")
        local kx = number(pose.scale_x, 1, "pose scale_x")
        local ky = number(pose.scale_y, kx, "pose scale_y")
        local skin = if pose.skin ~= nil then skins[pose.skin] or error("SKELETON_SKIN_UNKNOWN: '" .. tostring(pose.skin) .. "'", 0) else base
        local fade = number(pose.opacity, 1, "pose opacity")
        local tint, only = pose.tint, pose.slots
        local order: any = nil
        if clip and clip.order then
            local at = find(clip.order.times.times, time)
            if at > 0 then order = clip.order.orders[at] end
        end
        local count = 0
        for place = 1, #slots do
            local i = if order then order[place] else place
            local slot = slots[i]
            if only and not only[slot.name] then continue end
            local name: any = slot.attachment
            local s = clip and clip.slots[i]
            if s and s.attachment then
                local at = find(s.attachment.times, time)
                if at > 0 then name = s.names[at] end
            end
            if not name then continue end
            local a = (skin[i] and skin[i][name]) or (base[i] and base[i][name])
            if not a then continue end
            local cr, cg, cb, ca = slot.color[1], slot.color[2], slot.color[3], slot.color[4]
            if s then
                if s.rgba then
                    cr, cg, cb, ca = sample(s.rgba, 1, time, cr), sample(s.rgba, 2, time, cg), sample(s.rgba, 3, time, cb), sample(s.rgba, 4, time, ca)
                end
                if s.rgb then cr, cg, cb = sample(s.rgb, 1, time, cr), sample(s.rgb, 2, time, cg), sample(s.rgb, 3, time, cb) end
                if s.alpha then ca = sample(s.alpha, 1, time, ca) end
            end
            local alpha = math.clamp(ca * a.color[4] * fade, 0, 1)
            if alpha <= 0 then continue end
            cr, cg, cb = cr * a.color[1], cg * a.color[2], cb * a.color[3]
            if tint then cr, cg, cb = cr * tint[1], cg * tint[2], cb * tint[3] end
            local w = world[slot.bone]
            count += 1
            table.insert(out, {
                asset = a.asset, rect = UNIT, source = a.source, opacity = if alpha < 1 then alpha else nil,
                tint = if cr < 1 or cg < 1 or cb < 1 then { math.clamp(cr, 0, 1), math.clamp(cg, 0, 1), math.clamp(cb, 0, 1) } else nil,
                transform = {
                    a = (w[1] * a.ax + w[2] * a.ay) * kx, c = (w[1] * a.bx + w[2] * a.by) * kx, tx = X + (w[1] * a.x + w[2] * a.y + w[5]) * kx,
                    b = (w[3] * a.ax + w[4] * a.ay) * ky, d = (w[3] * a.bx + w[4] * a.by) * ky, ty = Y + (w[3] * a.x + w[4] * a.y + w[6]) * ky,
                },
            })
        end
        return count
    end
    -- Where a point of a bone stands on the stage: a muzzle, a hand, a foot.
    function skeleton.point(bone: string, pose: any, x: number?, y: number?): (number, number)
        local i = boneIndex[bone] or error("SKELETON_BONE_UNKNOWN: '" .. tostring(bone) .. "'", 0)
        solve(pose)
        local w, kx = world[i], number(pose.scale_x, 1, "pose scale_x")
        local ky = number(pose.scale_y, kx, "pose scale_y")
        local px, py = x or 0, y or 0
        return number(pose.x, 0, "pose x") + (w[1] * px + w[2] * py + w[5]) * kx, number(pose.y, 0, "pose y") + (w[3] * px + w[4] * py + w[6]) * ky
    end
    -- Events with after < time <= upto of an animation played once.
    function skeleton.events(animation: string, after: number, upto: number): { any }
        local clip = clips[animation] or error("SKELETON_ANIMATION_UNKNOWN: '" .. tostring(animation) .. "'", 0)
        local out: { any } = {}
        for _, e in ipairs(clip.events) do
            if e.time > after and e.time <= upto then table.insert(out, e) end
        end
        return out
    end
    return table.freeze(skeleton)
end
return table.freeze({
    info = function(): any
        local result = table.clone(metadata)
        result.declared = declared
        return table.freeze(result)
    end,
    create = create,
})
