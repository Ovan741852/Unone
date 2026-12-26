--!strict
-- BEGIN UNONE API TYPES
-- Unone public Luau contract.
--
-- This file is the engine's own copy and the single source of truth. A test
-- asserts every API in the engine's semantic index appears here, so the two
-- cannot drift. Write it into a project with:
--     game api typings --output <path>
-- project init inlines it into the entry script, so `game check --types`
-- means something from the first line; modules the entry `require`s
-- (docs/script-modules.md) are checked through it.
-- Official SDK-bundled Luau packages use typed API namespaces such as
-- api.ui.components; declare their exact runtime_packages versions in the project.
-- Refresh an existing marked type block without replacing game code with:
--     game --project <root> api typings --update-script <project-relative-script>
--
-- Game-owned models, ViewModels, Views and save schemas belong in the game.

export type Vec2 = { x: number, y: number }
export type Vec3 = { x: number, y: number, z: number }
export type Transform2D = { position: Vec2, rotation: number, scale: Vec2 }
export type Transform3D = { position: Vec3, rotation: Vec3, scale: Vec3 }
export type Camera3DTransform = { position: Vec3, target: Vec3, fovDegrees: number }

export type ObservationValue =
    nil
    | boolean
    | number
    | string
    | {[string]: ObservationValue}
    | {ObservationValue}

-- Runtime entity components use the scene entity fields, names and defaults.
-- sheet splits the texture into equal cells; frame picks one, numbered from 0
-- left to right, then top to bottom.
export type SpriteSheet = { columns: number, rows: number }
export type SpriteData = {
    asset: string, size: Vec2?, visible: boolean?, layer: number?,
    sheet: SpriteSheet?, frame: number?,
    -- opacity multiplies alpha (0..1, default 1); flip_x mirrors left to right;
    -- order sorts inside the layer (lower first, then the entity id).
    opacity: number?, flip_x: boolean?, order: number?,
}
-- Sheet cells stepped on the fixed tick; loop defaults to true.
export type SpriteAnimationData = { frames: {number}, fps: number, loop: boolean? }
export type Mesh3DData = { asset: string, visible: boolean? }
export type RigidBody2DData = {
    body_type: ("dynamic" | "static")?, mass: number?, radius: number?,
    velocity: Vec2?, restitution: number?,
}
export type EntityAnimationData = { asset: string, animation: string, loop: boolean?, speed: number? }
export type EntityComponents = {
    transform: Vec2?, rotation: number?, scale: Vec2?, transform3d: Transform3D?,
    sprite: SpriteData?, shader_material: string?, mesh3d: Mesh3DData?,
    rigidbody: RigidBody2DData?, animation: EntityAnimationData?,
    sprite_animation: SpriteAnimationData?,
}

export type EntityApi = {
    -- Without components this creates a bare entity; with them, a rendered or
    -- physical object validated exactly like a scene entity.
    spawn: (name: string, components: EntityComponents?) -> string,
    despawn: (id: string) -> (),
    setSpriteVisible: (id: string, visible: boolean) -> (),
    -- Replace the sprite (e.g. swap its asset); nil removes it.
    setSprite: (id: string, sprite: SpriteData?) -> (),
    -- Draw one sheet cell and stop any sprite animation.
    setSpriteFrame: (id: string, frame: number) -> (),
    -- Replaying the clip already playing, even a finished one, changes nothing.
    playSpriteAnimation: (id: string, clip: SpriteAnimationData) -> (),
    -- The cell drawn now, and whether a non-looping clip has completed.
    getSpriteFrame: (id: string) -> (number, boolean),
    getPosition: (id: string) -> Vec2,
    setPosition: (id: string, position: Vec2) -> (),
    getVelocity: (id: string) -> Vec2,
    setVelocity: (id: string, velocity: Vec2) -> (),
    getTransform2D: (id: string) -> Transform2D,
    setTransform2D: (id: string, transform: Transform2D) -> (),
    getTransform3D: (id: string) -> Transform3D,
    setTransform3D: (id: string, transform: Transform3D) -> (),
}

export type HeightfieldDefinition = {
    width: number, depth: number, heights: {number}, cell_size: number,
    origin: Vec3, texture: string,
}
export type HeightfieldPatch = {x: number, z: number, width: number, depth: number, heights: {number}}
export type HeightfieldApi = {
    -- Native presentation geometry; no collision or game-owned editing rules.
    -- Row-major X-fast samples; update rectangles use zero-based sample indices.
    set: (id: string, definition: HeightfieldDefinition) -> (),
    update: (id: string, patch: HeightfieldPatch) -> (),
    remove: (id: string) -> (),
}

export type Geometry3DMaterial = {
    -- Unlit: texture (when declared) times vertex RGBA. Transparent meshes draw in
    -- `order` after opaque ones and never write depth; additive ones do the same but
    -- add color times alpha to the picture, for glow and light.
    blend: ("opaque" | "cutout" | "transparent" | "additive")?, alpha_cutoff: number?, double_sided: boolean?,
    filter: ("nearest" | "linear")?, address: ("clamp" | "repeat")?, order: number?,
    -- "screen": 44B vertices (anchor.xyz, pixel offset.xy with +y down, uv, RGBA) keep
    -- their pixel size facing the screen; depth_bias moves only the depth test toward the camera.
    billboard: ("none" | "screen")?, depth_bias: number?,
    -- A scene.shader_materials ID: its fragment stage shades the mesh, its optional
    -- vertex stage places it, and its declared attributes follow each vertex's RGBA.
    shader: string?,
}
export type Geometry3D = {
    --36B f32LE vertex: position.xyz, uv (v0 bottom), linear RGBA 0..1; u32LE triangle indices.
    vertices: buffer, indices: buffer, texture: string?, transform: Transform3D?,
    material: Geometry3DMaterial?, visible: boolean?,
    -- Only the first vertex_count vertices and index_count indices form the mesh; the rest of
    -- each buffer is not read. Keep one large buffer for a mesh whose size changes every tick.
    vertex_count: number?, index_count: number?,
}
-- One instance's colour for setTransforms: tint r, g, b and opacity, each 0..1, multiplying its vertex colours.
export type Geometry3DInstanceColor = { tint: {number}?, opacity: number? }
-- Where a mesh's copies stay, in its own coordinates: around its vertices, or inside a ball (center 0,0,0 when left out).
export type Geometry3DBounds = "vertices" | { radius: number, center: Vec3? }
-- A simpler version of a mesh: u32LE triangle indices into the mesh's own vertices, drawn while a copy's ball (its bounds)
-- covers no more than this share of the picture's height. index_count reads only the first part of the buffer.
export type Geometry3DLevel = { indices: buffer, size: number, index_count: number? }
export type Geometry3DApi = {
    -- Retained world-space mesh placed by the camera on the GPU, curvature included.
    -- Identical content keeps its revision; transform/visibility changes resend no vertices.
    set: (id: string, geometry: Geometry3D) -> (),
    setTransform: (id: string, transform: Transform3D) -> (),
    -- Draws the mesh once per transform as GPU instances (at most 4096). colors, when given, has one entry
    -- per transform; without it every instance is white and opaque.
    setTransforms: (id: string, transforms: {Transform3D}, colors: {Geometry3DInstanceColor}?) -> (),
    -- Draws the mesh once per 64-byte record, the first count of them (at most 4096): 16 little-endian f32,
    -- where the mesh's local x axis lands (xyz), its y axis, its z axis, the position, then tint r, g, b and
    -- opacity (0..1, multiplying vertex colours). Vertex (x,y,z) draws at position + x*xAxis + y*yAxis + z*zAxis,
    -- so any affine pose works, sheared or mirrored. Replaces setTransform(s) placements, and they replace these.
    setInstances: (id: string, instances: buffer, count: number) -> (),
    setVisible: (id: string, visible: boolean) -> (),
    -- Players skip copies out of the 3D camera's sight. They know by themselves where a mesh stays unless its shader has
    -- a vertex stage: say it here ("vertices" when that stage only places them), or every copy is always drawn.
    -- nil takes it back, and so does set.
    setBounds: (id: string, bounds: Geometry3DBounds?) -> (),
    -- Batching: players draw the meshes of one batch that share a texture and a material as one mesh, in one draw. Each
    -- keeps its id and is moved, tinted, hidden and removed as before. Things that stand still make a static batch; for
    -- small moving ones the joined vertices are worked out again whenever one moves (a dynamic batch). Off unless you
    -- name a batch; nil takes it back, and so does set. When it pays: docs/geometry3d.md, "Batches".
    setBatch: (id: string, batch: string?) -> (),
    -- Level of detail: at most 3 simpler versions, each with fewer triangles and a smaller size than the one before.
    -- Each copy is drawn with the simplest one its size in the picture allows. New content in set drops them.
    setLevels: (id: string, levels: {Geometry3DLevel}?) -> (),
    remove: (id: string) -> (),
}

-- Timed effects. Kinds (shapes, paths, channels over age) are scene data in fx_kinds, see docs/timed-fx.md;
-- a piece is emitted once and the engine draws it from its age.
export type FxParams = {[string]: number | Vec3}
export type FxEmit = {at: Vec3, facing: number?, params: FxParams?, seed: number?}
export type FxPartSample = {point: Vec3, alpha: number, stations: {Vec3}?, [string]: number | Vec3 | {Vec3}}
export type FxSample = {age: number, ended_at: number?, fade: number, parts: {[string]: FxPartSample}}
export type FxStats = {alive: number, max: number, dropped: number, by_kind: {[string]: {alive: number, dropped: number}}}
export type FxApi = {
    -- facing: radians anticlockwise about the project's up (fx.up), 0 along +x. Returns an id like "fx:3:0".
    emit: (kind: string, piece: FxEmit) -> string,
    emitMany: (kind: string, pieces: {FxEmit}) -> (),
    -- Moves, turns or re-parameterises a live piece; false once it has ended.
    update: (id: string, change: {at: Vec3?, facing: number?, params: FxParams?}) -> boolean,
    -- Death fade now, then gone; false once it has ended. A finished piece starts no "then".
    finish: (id: string) -> boolean,
    -- Gone this frame, without a fade.
    stop: (id: string) -> boolean,
    -- Every clock a kind names starts at time 0, rate 1. rate 0 pauses.
    clock: (clock: string, change: {rate: number?, time: number?}) -> (),
    time: (clock: string) -> number,
    -- The numbers the GPU draws, for tests: nil once the piece has ended.
    sample: (id: string, age: number?) -> FxSample?,
    stats: () -> FxStats,
}

-- Tweens: named timelines of numbers the engine moves every fixed frame, see docs/tween.md.
export type TweenEase =
    "linear" | "smooth" | "ease_in" | "ease_out" | "ease_in_out" | "ease_back" | "anticipate" | "spring" | "bounce" | "arch" | "step"
-- {seconds, value, ease?}: the ease is the curve that arrives at this key.
export type TweenKey = {number | TweenEase}
export type TweenTrack = {TweenKey}
export type TweenTimeline = {
    -- Numbers the game reads with value and values.
    values: {[string]: TweenTrack}?,
    -- By entity id: x, y, rotation, scale, scale_x, scale_y, opacity; with a Transform3D also z, scale_z and
    -- rotation_x, rotation_y, rotation_z instead of rotation. A track that begins after 0 starts from where it is.
    entities: {[string]: {[string]: TweenTrack}}?,
    -- By shader material: its uniforms that are one number.
    uniforms: {[string]: {[string]: TweenTrack}}?,
    -- Moments in seconds, for passed.
    marks: {[string]: number}?,
    clock: string?,
    loop: ("repeat" | "mirror")?,
    delay: number?,
    -- false: forget the values when it ends (default true: they can be read until stop or the next play).
    hold: boolean?,
}
export type TweenToOptions = {ease: TweenEase?, delay: number?, clock: string?, name: string?}
export type TweenInfo = {
    name: string, clock: string, time: number, length: number, playing: boolean, looped: boolean, started_frame: number,
    values: {string}, drives: {string},
}
export type TweenStats = {
    playing: number, held: number, max: number, driving: number, started: number, ended: number,
    taken: number, lost: number, dropped: number,
}
export type TweenApi = {
    -- Starts it, over again if the name is playing.
    play: (name: string, timeline: TweenTimeline) -> (),
    -- From where the entity is, "ease_out" unless options say otherwise. Returns the tween's name.
    to: (entity: string, to: {[string]: number}, seconds: number, options: TweenToOptions?) -> string,
    -- Forgets it; what it drove stays where it is.
    stop: (name: string) -> boolean,
    -- Jumps to the last keys; false when it is not playing. Marks jumped over do not pass.
    finish: (name: string) -> boolean,
    seek: (name: string, seconds: number) -> boolean,
    -- Makes a clock, or paces one (rate 0 pauses); a clock of the scene's fx kinds moves both.
    clock: (clock: string, change: {rate: number?, time: number?}) -> (),
    -- The last key's value once it has ended; fallback when no such tween is kept.
    value: (name: string, value: string, fallback: number?) -> number,
    values: (name: string) -> {[string]: number}?,
    time: (name: string) -> number?,
    isPlaying: (name: string) -> boolean,
    -- True in the one update in which the tween reaches the mark.
    passed: (name: string, mark: string) -> boolean,
    list: () -> {TweenInfo},
    stats: () -> TweenStats,
}

export type Instances3DApi = {
    -- Packed little-endian f32 records: position.xyz, quaternion.xyzw, scale.xyz (40 bytes).
    -- Replaces a complete batch atomically; max 262144 instances / 256 batches per world.
    set: (id: string, asset: string, transforms: buffer) -> (),
    remove: (id: string) -> (),
}

export type ProjectedGeometry = {
    --40B f32LE vertex: clip.xyzw (0..w depth), uv, RGBA; u32LE triangle indices.
    --Official mesh UV convention(v0 bottom); engine owns transport and GPU resources.
    texture: string, vertices: buffer, indices: buffer,
    order: number?, depth_test: boolean?, depth_write: boolean?,
    scissor: {x: number,y: number,width: number,height: number}?,
    color_mode: ("linear" | "encoded")?, filter: ("nearest" | "linear")?,
    sampling_space: ("linear" | "encoded")?, address_mode: ("clamp" | "repeat")?, alpha_cutoff: number?, alpha_compare: ("greater_equal" | "greater")?,
    --source_over blends straight alpha over, add adds rgb*alpha (a specular pass); both keep depth_test/depth_write. WebGL host-raster only.
    --Use alpha_cutoff=0 for full-alpha artwork; opaque defaults/snapshots are unchanged.
    blend: ("opaque" | "source_over" | "add")?,
}
export type ProjectedCompare = "never" | "less" | "equal" | "less_equal" | "greater" | "not_equal" | "greater_equal" | "always"
export type ProjectedFrameMaterial = {
    rgb: "texture_times_vertex", texture_alpha: "sampled" | "one",
    alpha: "texture" | "vertex" | "texture_times_vertex",
    alpha_test: {enabled: boolean, compare: ProjectedCompare, reference: number},
    blend: {enabled: boolean, operation: "add", source: "source_alpha", destination: "one" | "one_minus_source_alpha"},
    depth: {test: boolean, write: boolean, compare: ProjectedCompare},
    sampler: {min: "nearest" | "linear", mag: "nearest" | "linear", address_u: "clamp" | "repeat", address_v: "clamp" | "repeat"},
}
export type ProjectedFrameDraw = {
    id: string, texture: string, vertices: buffer, indices: buffer,
    clip_policy: "clip" | "inside", material: ProjectedFrameMaterial,
    scissor: {x: number,y: number,width: number,height: number}?,
}
export type ProjectedFrame = {
    profile: "rgb8_encoded_rebuild_v1" | "rgb8_encoded_gouraud_v1", initial: {rgb8: {number},depth: number}, draws: {ProjectedFrameDraw},
}
export type ProjectedApi = {
    -- Atomic ordered encoded-RGB reference frame. Requires explicit official Web profile.
    -- Caller supplies known initial RGB/depth and every predecessor draw; no previous-RAF accumulation.
    setFrame: (frame: ProjectedFrame) -> (),
    set: (id: string, geometry: ProjectedGeometry) -> (),
    remove: (id: string) -> (),
    setWorldVisible: (visible: boolean) -> (),
    getViewport: () -> {width: number, height: number, aspect: number, scale: number, revision: number},
}

export type EscapeBehavior = "action" | "quit"
export type ApplicationApi = {
    -- Defaults to quit. Action mode publishes neutral Escape input for game policy.
    setEscapeBehavior: (behavior: EscapeBehavior) -> (),
    -- Monotonic host intent; native exits after successfully presenting this state.
    -- The game owns confirmation. Headless records the latch without GPU evidence.
    requestQuit: () -> (),
    -- False on a tick the host runs to catch up, whose output no one will see: another tick
    -- follows before the next frame. For skipping presentation work, never for rules:
    -- replays, measurements and runs without a player always say true.
    presenting: () -> boolean,
}

export type PhysicalModifiers = {shift:boolean,control:boolean,alt:boolean,meta:boolean,alt_graph:boolean?,caps_lock:boolean?,num_lock:boolean?}
export type PhysicalViewport = {revision:number,width:number,height:number,rect_left:number,rect_top:number,css_width:number,css_height:number,device_pixel_ratio:number}
export type PhysicalPoint = {x:number,y:number,inside:boolean,viewport:PhysicalViewport}
export type PhysicalCommon = {sequence:number,received_us:number,origin:"browser"|"host_synthetic"|"fixture",route:"control"|"game"|"engine_ui"|"host_ui"}
export type PhysicalInputEvent = PhysicalCommon & (
    {kind:"key",code:string,location:number,state:"down"|"up",["repeat"]:boolean,is_composing:boolean,modifiers:PhysicalModifiers}
    | {kind:"pointer",pointer_id:number,pointer_type:"mouse"|"pen"|"touch",phase:"down"|"up"|"move"|"cancel",button:number,buttons:number,point:PhysicalPoint?,modifiers:PhysicalModifiers}
    | {kind:"wheel",delta_x:number,delta_y:number,delta_z:number,unit:"pixel"|"line"|"page",point:PhysicalPoint,modifiers:PhysicalModifiers}
    | {kind:"capture",pointer_id:number,captured:boolean,source:"got"|"lost"}
    | {kind:"focus",focused:boolean,scope:"game"|"window"}
    | {kind:"reset",scope:"all"|"pointer",pointer_id:number?,reason:string}
    | {kind:"viewport",viewport:PhysicalViewport}
    | {kind:"network",state:"open"|"message"|"peer_join"|"peer_leave"|"closed"|"error",peer:number,data:string?})
export type PhysicalInputBatch = {profile:"ordered_physical_v1",epoch:number,after_sequence:number,through_sequence:number,events:{PhysicalInputEvent}}
export type GestureViewport = {
    read revision:number, read width:number, read height:number,
    read rect_left:number, read rect_top:number, read css_width:number, read css_height:number, read device_pixel_ratio:number,
}
export type GesturePoint = {read x:number, read y:number, read inside:boolean, read viewport:GestureViewport}
export type GestureOptions = {
    -- Distances use the pixels of the batch points: physical canvas pixels, or design pixels with
    -- display.pixels "design"; not normalized UI or CSS pixels.
    panThreshold: number?, -- default 6, finite >= 0
    minPinchDistance: number?, -- default 2, finite > 0
    enabled: boolean?, -- default true; changes cancel held contacts
    accept: ((point: GesturePoint) -> boolean)?, -- tested only on game-owned down
}
export type GestureEvent = {
    read kind: "pan" | "transform",
    read phase: "start" | "change" | "end" | "cancel",
    read x: number, read y: number, read previousX: number, read previousY: number,
    read deltaX: number, read deltaY: number,
    read scale: number, -- new distance / previous distance; spread > 1
    read rotation: number, -- incremental radians, clockwise in top-left/y-down space
    read viewport: GestureViewport,
    read reason: string?,
}
export type GestureResult = {
    read consumed: boolean, read captured: boolean, read contacts: number, read events: {read [number]:GestureEvent},
}
export type GestureRecognizer = {
    -- Feed EVERY physical row exactly once in source order, including control/UI rows.
    -- Pure Luau recognition: does not consume Core input or apply camera/actions.
    read process: (event: PhysicalInputEvent) -> GestureResult,
    read cancel: () -> GestureResult,
    read setEnabled: (enabled: boolean) -> GestureResult,
    read status: () -> {read enabled: boolean, read contacts: number, read captured: boolean},
}
export type GesturesApi = {
    info: () -> {read name: string, read version: string, read kind: string, read entry: string, read api: string, read license: string, read declared: boolean},
    create: (options: GestureOptions?) -> GestureRecognizer,
}
-- One connected gamepad (docs/input-gamepad.md). Sticks are -1..1 with y up,
-- after a radial deadzone; triggers 0..1. Buttons are actions: Gamepad_A
-- (any pad) or Gamepad1_A..Gamepad4_A, read with isDown/wasPressed.
export type GamepadState = { slot: number, leftStick: Vec2, rightStick: Vec2, leftTrigger: number, rightTrigger: number }
export type InputApi = {
    gestures: GesturesApi,
    -- Slot 1..4, or the lowest connected slot when omitted; nil when not connected.
    getGamepad: (slot: number?) -> GamepadState?,
    -- Every connected gamepad, by slot.
    getGamepads: () -> {GamepadState},
    -- Current successful-tick text editing event; nil when no event for this ID.
    getTextInputInteraction: (id: string) -> UiTextInputInteraction?,
    -- Host data (docs/host-data.md): the JSON value a trusted custom renderer sent on this
    -- channel (hostActions.sendData), as a table, in the tick that consumed it; nil on other ticks.
    getHostData: (channel: string) -> any?,
    -- Tick-scope detached ordered ingress; nil outside update or for legacy input.
    getPhysicalBatch: () -> PhysicalInputBatch?,
    -- Current-tick host-projected UI event. Prefer createSlider().update(input).
    getSliderInteraction: (id: string) -> UiSliderInteraction?,
    isDown: (action: string) -> boolean,
    -- Non-consuming edges for the current simulation tick. Read in update;
    -- multiple reads return the same result. Held actions press only once.
    wasPressed: (action: string) -> boolean,
    -- O(1), non-consuming: any semantic wasPressed edge in this same snapshot.
    -- Gate only discrete press scanners; held/release/pointer/text/slider work stays live.
    hasPressedActions: () -> boolean,
    wasReleased: (action: string) -> boolean,
    getPointerPosition: () -> Vec2,
    getScreenPointerPosition: () -> Vec2,
    isPointerDown: () -> boolean,
}

export type RandomApi = {
    nextFloat: () -> number,
    nextInt: (min: number, max: number) -> number,
}

export type PhysicsApi = {
    applyImpulse: (id: string, impulse: Vec2) -> (),
}
export type SphereSweepTarget = { id: string, radius: number, previous_position: Vec3 }
export type SphereSweepHit = { id: string, fraction: number, point: Vec3, normal: Vec3 }
export type Physics3DApi = {
    getBody: (id: string) -> Body3D,
    addBody: (id: string, body: Body3D) -> (),
    removeBody: (id: string) -> (),
    setGravity: (value: Vec3) -> (),
    setVelocity: (id: string, value: Vec3) -> (),
    setAngularVelocity: (id: string, value: Vec3) -> (),
    applyImpulse: (id: string, value: Vec3) -> (),
    applyTorqueImpulse: (id: string, value: Vec3) -> (),
    addForce: (id: string, value: Vec3) -> (),
    addTorque: (id: string, value: Vec3) -> (),
    clearForces: (id: string) -> (),
    teleport: (id: string, pose: Pose3D) -> (),
    moveKinematic: (id: string, pose: Pose3D) -> (),
    raycast: (request: {from: Vec3, to: Vec3, filter: QueryFilter3D?}) -> SphereSweepHit?,
    castShape: (request: {pose: Pose3D, to: Vec3, shape: Shape3D, filter: QueryFilter3D?}) -> SphereSweepHit?,
    overlap: (request: {pose: Pose3D, shape: Shape3D, filter: QueryFilter3D?}) -> {string},
    snapshot: () -> any,
    contacts: () -> {{a: string,b: string,sensor: boolean,normal: Vec3,impulse: number,phase: string}},
    addJoint: (id: string, joint: {body_a:string,body_b:string,anchor_a:Vec3,anchor_b:Vec3,joint:JointKind3D,contacts_enabled:boolean?}) -> (),
    removeJoint: (id: string) -> (),
    sweepSphere: (request: { from: Vec3, to: Vec3, radius: number, targets: {SphereSweepTarget} }) -> SphereSweepHit?,
}
export type Pose3D = {position:Vec3,rotation:Vec3?}
export type Shape3D = {kind:"sphere",radius:number} | {kind:"box",half_extents:Vec3} | {kind:"capsule",half_height:number,radius:number} | {kind:"convex",vertices:{Vec3}} | {kind:"trimesh",vertices:{Vec3},indices:{{number}}}
export type Body3D = {body_type:"dynamic"|"static"|"kinematic",shape:Shape3D,mass:number?,velocity:Vec3?,angular_velocity:Vec3?,friction:number?,restitution:number?,linear_damping:number?,angular_damping:number?,gravity_scale:number?,sensor:boolean?,ccd:boolean?,lock_rotation:boolean?,can_sleep:boolean?,membership:number?,filter:number?}
export type QueryFilter3D = {membership:number?,filter:number?,exclude:string?,include_sensors:boolean?}
export type JointKind3D = {kind:"fixed"}|{kind:"spherical"}|{kind:"revolute",axis:Vec3,limits:{number}?}

export type CameraApi = {
    -- Canonical Unity-like camera: one 3D transform plus a projection mode.
    -- `orthographic` is the 2D-compatible projection; `perspective` is the
    -- regular 3D projection. The old 2D calls below remain compatibility
    -- helpers and should not be used to model a second camera.
    getProjection: () -> ("orthographic" | "perspective"),
    setProjection: (projection: "orthographic" | "perspective") -> (),
    getTransform: () -> CameraTransform,
    setTransform: (transform: CameraTransformInput) -> (),
    getPosition: () -> Vec2,
    setPosition: (position: Vec2) -> (),
    getZoom: () -> number,
    setZoom: (zoom: number) -> (),
}

export type CameraTransform = {
    projection: "orthographic" | "perspective",
    position: Vec3,
    target: Vec3,
    fovDegrees: number?,
    orthographicSize: number?,
    curvature: number?,
    rect: CameraRect?,
    handedness: ("right" | "left")?,
    up: Vec3?,
}

-- Normalized viewport rectangle with a lower-left origin; the default is the whole surface.
export type CameraRect = { x: number, y: number, width: number, height: number }

export type CameraTransformInput = {
    projection: ("orthographic" | "perspective")?,
    position: Vec3,
    target: Vec3?,
    fovDegrees: number?,
    orthographicSize: number?,
    -- Perspective only. Bends world geometry around `target`: in view space relative to
    -- the target, y -= curvature * (x^2 + z^2). Omitted values keep the current setting.
    curvature: number?,
    rect: CameraRect?,
    -- "left": x right, y up and z away from the viewer at identity (Direct3D/Unity).
    handedness: ("right" | "left")?,
    -- The world direction toward the top of the picture; {x=0,y=1,z=0} at first. Say
    -- {x=0,y=0,z=1} where the ground is the xy plane, and the camera can circle its
    -- target with a level horizon; a slanted direction rolls the picture.
    up: Vec3?,
}

export type Camera3DApi = {
    getTransform: () -> Camera3DTransform,
    setPosition: (position: Vec3) -> (),
    setTarget: (target: Vec3) -> (),
}

export type ObservationApi = {
    set: (key: string, value: ObservationValue) -> (),
    -- Without a key: whether the host reads every observation. With one: whether it reads
    -- that key. Native runs, tests and replays always say true. Only for skipping work that
    -- builds observations, never for rules.
    wanted: (key: string?) -> boolean,
    array: ((values: nil) -> {ObservationValue}) & (<T>(values: {T}) -> {T}),
    setArray: <T>(key: string, values: {T}?) -> (),
}

-- The UI design space is 0..100 on both axes and **y points UP**: y = 0 is the
-- bottom of the screen, y = 100 the top, and a rect grows upward from its y.
-- Most UI systems are y-down, so this is the single easiest thing to get wrong
-- when you cannot see the screen.
--
-- A UI node declares its placement exactly one of two ways.
--
-- `rect` is absolute in the 0..100 design space; use it when the layout is not
-- edge relative, such as a ring laid out with trigonometry.
-- It may reach over the edge, or wait up to one stage outside (-100..200), to
-- slide in and out; what is outside the stage is not drawn.
--
-- `anchor` + `size` (+ optional `offset` and `pivot`) is edge relative. Its
-- numbers are vertical units on both axes -- percent of the viewport height --
-- so a box keeps its shape and its distance from the edge on any screen shape.
-- The engine resolves it against the viewport the host reports.
export type UiAnchor =
    "top_left" | "top" | "top_right"
    | "left" | "center" | "right"
    | "bottom_left" | "bottom" | "bottom_right"

export type UiCursor = {kind:"default"}|{kind:"hidden"}|{kind:"image",asset:string,width:number,height:number,hotspot_x:number,hotspot_y:number,filter:"nearest"|"linear"}
-- Each horizontal inset is a percentage of the stage width, each vertical
-- inset a percentage of the stage height. Bounds use a top-left origin;
-- rect uses the same bottom-left origin as a stage UI leaf.
export type UiStageViewport = {
    read aspect: number, read revision: number,
    read safeInsets: {read left:number, read top:number, read right:number, read bottom:number},
    read safeBounds: UiViewport, read safeRect: UiRect,
}
export type UiApi = {
    -- Official Web cursor overlay; pixels/hotspot use drawing-buffer units, y-down.
    setCursor: (cursor:UiCursor) -> (),
    -- Stateful immutable artwork definitions; call outside pure View/renderItem.
    imageBatch: UiImageBatchApi,
    components: UiComponentsApi,
    skeleton: SkeletonApi,
    -- True when published. A tree over a capacity limit (UI_NODE_LIMIT,
    -- UI_DEPTH_LIMIT, UI_STRING_LIMIT, UI_VIRTUAL_ITEM_LIMIT) raises under the
    -- strict default and returns false in a production Web or native player,
    -- which keeps the previous screen; inspect().last_rejection says why.
    setRoot: (root: UiScreen) -> boolean,
    -- Host stage observation. Use layout.resolve(view, view.safeBounds) for a safe region.
    getViewport: () -> UiStageViewport,
    -- Map a local 0..100, bottom-left rect into the current usable stage area.
    fitSafeArea: (rect: UiRect) -> UiRect,
    -- Helpers return a real scroll_view node. Content is local top-left/y-down;
    -- viewport uses explicit left/top; never pass a stage x/y rect here.
    scrollView: (options: UiScrollOptions) -> UiScrollNode,
    virtualList: <T>(options: UiVirtualOptions<T>) -> UiScrollNode,
    virtualGrid: <T>(options: UiVirtualGridOptions<T>) -> UiScrollNode,
    -- Actual host ceilings and the last valid tree's node/subtree usage, plus
    -- rejections (count) and last_rejection {code, frame, path?, node?, used?,
    -- limit?, message} for the latest publish refused for capacity.
    inspect: () -> ObservationValue,
}
-- Borrowed mutable authored tables are accepted; constructor results expose readonly views.
-- Runtime recursive freezing is authoritative; analyzer builtins such as table.clear have gaps.
export type UiReadArray<T> = {read [number]:T}
-- Optional mutable authoring descriptors. Constructors borrow these values,
-- copy unowned input and never freeze or retain caller-owned tables.
export type UiRectInput = {x:number,y:number,width:number,height:number}
export type UiRect = {read x: number, read y: number, read width: number, read height: number}
-- Every style length uses vertical units (1 = 1% of viewport height).
-- Styles belong to one leaf, with no implicit inheritance. An explicit
-- font_size does not change when its box changes and never silently shrinks.
export type UiColor = UiReadArray<number> -- exactly four RGBA values, each in 0..1
export type UiInsets = {read left: number?, read top: number?, read right: number?, read bottom: number?}
-- Viewport-height units; positive y paints downward. Sharp same-layout glyph copy.
export type UiTextShadow = {read offset_x: number, read offset_y: number, read color: UiColor}
export type UiStyle = {
    read text_shadow: UiTextShadow?,
    read font_family: string?, read font_size: number?, read font_weight: number?,
    read line_height: number?, read letter_spacing: number?, read color: UiColor?,
    read text_align: ("start" | "center" | "end")?,
    read vertical_align: ("top" | "middle" | "bottom")?,
    read wrap: ("none" | "word")?, read overflow: ("clip" | "ellipsis")?,
    read padding: UiInsets?, read background: UiColor?, read border_color: UiColor?,
    read border_width: number?, read border_radius: number?, read opacity: number?,
}
export type UiStyleInput = {
    text_shadow: {offset_x:number,offset_y:number,color:{number}}?,
    font_family:string?,font_size:number?,font_weight:number?,
    line_height:number?,letter_spacing:number?,color:{number}?,
    text_align:("start"|"center"|"end")?,
    vertical_align:("top"|"middle"|"bottom")?,
    wrap:("none"|"word")?,overflow:("clip"|"ellipsis")?,
    padding:{left:number?,top:number?,right:number?,bottom:number?}?,
    background:{number}?,border_color:{number}?,
    border_width:number?,border_radius:number?,opacity:number?,
}
export type UiPlacement = {
    read rect: UiRect?, read anchor: UiAnchor?, read pivot: UiAnchor?,
    read offset: {read x: number?, read y: number?}?, read size: {read width: number, read height: number}?,
}
export type UiTextNode = UiPlacement & {
    read kind: "text", read id: string, read text: string?, read style: UiStyle?,
}
export type UiButtonNode = UiPlacement & {
    read kind: "button", read id: string, read text: string?, read action: string, read style: UiStyle?,
}
-- No paint/style/children; ordinary semantic action and button capture lifetime.
export type UiInputRegionNode = UiPlacement & {
    read kind: "input_region", read id: string, read action: string,
    -- true: the captured press also reaches input.isPointerDown and the pointer positions, so it can start a drag.
    read share_pointer: boolean?,
}
export type UiTextInputNode = UiPlacement & {
    read kind: "text_input", read id: string, read text: string?, read placeholder: string?, read max_length: number?,
    read focused: boolean?, read enabled: boolean?, read style: UiStyle?,
}
export type UiTextInputInteraction = {
    phase: "change" | "submit" | "cancel" | "focus" | "blur", text: string, composing: boolean,
}
export type UiSliderNode = UiPlacement & {
    read kind: "slider", read id: string, read text: string?, read action: string, read style: UiStyle?,
    read drag: UiSliderDrag?,
}
export type UiSliderInteraction = {phase: "start" | "drag" | "end" | "cancel", ratio: number}
export type UiSliderDrag = {
    read axis: "horizontal" | "vertical", read reverse: boolean, read enabled: boolean,
    read track_rect: UiRect, read hit_rect: UiRect,
}
export type UiSliderOptions = {
    id: string, value: number, min: number?, max: number?, step: number?,
    axis: ("horizontal" | "vertical")?, reverse: boolean?,
    onChange: never?, onClick: never?,
}
-- Explicit rects in the node's current stage/scroll space; no duplicate pointer
-- mapping in projects. Hosts project, clip and capture these together.
export type UiSliderViewProps = {
    rect: UiRect, trackRect: UiRect?, hitPadding: number?, enabled: boolean?,
    text: string?, action: string?, style: UiStyle?,
    onChange: never?, value: never?,
}
export type UiSliderUpdate = {
    value: number, changed: boolean, dragging: boolean,
    started: boolean, released: boolean, cancelled: boolean,
}
export type UiSliderControl = {
    view: (props: UiSliderViewProps) -> UiSliderNode,
    update: (input: InputApi) -> UiSliderUpdate,
    getValue: () -> number,
    setValue: (value: number) -> (),
    cancel: () -> (),
}
export type UiComboBoxNode = UiPlacement & {
    read kind: "combobox", read id: string, read text: string?, read action: string,
    read expanded: boolean?, read style: UiStyle?,
}
-- Image and panel styles accept box fields; typography requires a text leaf.
-- A decorative surface may explicitly belong to its screen or an ancestor
-- component in the same coordinate space. This never changes placement/order.
export type UiBackgroundScope = {read screen: true} | {read component: string}
export type UiImageNode = UiPlacement & {
    read kind: "image", read id: string, read asset: string, read fit: ("contain" | "cover" | "stretch")?,
    read alt: string?, read slice: UiSlice?, read style: UiStyle?, read background_for: UiBackgroundScope?,
}
-- Ordered, noninteractive artwork. Quads use the batch's coordinate space;
-- source is an optional pixel crop, while rect is an absolute design rectangle.
-- tint is exactly three r,g,b values in 0..1 multiplying the texture colour
-- (alpha unchanged); omitted means white.
export type UiImageQuad = {
    read asset: string, read rect: UiRect,
    read source: {read x:number,read y:number,read width:number,read height:number}?, read opacity: number?,
    read tint: UiReadArray<number>?,
    -- Turns, scales, slants or moves this quad over the corners of rect, in the batch's
    -- coordinates; it may then leave the batch rectangle, which clips it. Not with pixel_snap.
    read transform: UiImageTransform?,
}
export type UiImageQuadInput = {
    asset:string,rect:UiRectInput,source:UiRectInput?,opacity:number?,tint:{number}?,transform:UiImageTransform?,
}
-- x'=a*x+c*y+tx, y'=b*x+d*y+ty. Maps retained local coordinates to stage y-up.
export type UiImageTransform = {read a:number,read b:number,read c:number,read d:number,read tx:number,read ty:number}
export type UiImageBatchDefinition = {read bounds:UiRect,read quads:UiReadArray<UiImageQuad>}
export type UiImageBatchDefinitionInput = {bounds:UiRectInput,quads:{UiImageQuadInput}}
export type UiImageBatchApi = {
    define: (id:string, content:UiImageBatchDefinition) -> (),
    remove: (id:string) -> boolean,
}
-- @unone/skeleton (docs/skeleton-animation.md): bones for UI artwork from Spine-format JSON.
-- x, y place the skeleton's origin and scale_x, scale_y are stage units per skeleton unit; the
-- stage is 100 x 100, so keep scale_x = scale_y / aspect for an undistorted picture.
export type SkeletonClip = {read animation:string?,read time:number?,read loop:boolean?}
export type SkeletonPose = {
    read animation:string?,read time:number?,read loop:boolean?,
    -- Cross-fade: from is the clip left behind, mix 0..1 how much of the new one shows.
    read from:SkeletonClip?,read mix:number?,
    read x:number?,read y:number?,read scale_x:number?,read scale_y:number?,
    read skin:string?,read opacity:number?,read tint:UiReadArray<number>?,
    -- Draw only these slots.
    read slots:{read [string]:boolean}?,
}
export type SkeletonRegion = {read asset:string,read source:UiRect?}
export type SkeletonEvent = {read name:string,read time:number,read int:number?,read float:number?,read string:string?}
export type Skeleton = {
    -- Seconds of every animation.
    read animations:{read [string]:number},
    -- Appends the pose to image_batch quads and returns how many.
    read draw:(out:{UiImageQuadInput},pose:SkeletonPose) -> number,
    read point:(bone:string,pose:SkeletonPose,x:number?,y:number?) -> (number,number),
    read events:(animation:string,after:number,upto:number) -> {SkeletonEvent},
}
export type SkeletonApi = {
    info: () -> {read name:string,read version:string,read kind:string,read entry:string,read api:string,read license:string,read declared:boolean},
    create: (data:any,regions:{read [string]:SkeletonRegion}) -> Skeleton,
}
export type UiInlineImageBatchNode = {
    read kind: "image_batch", read id: string, read rect: UiRect, read quads: UiReadArray<UiImageQuad>,
    read background_for: UiBackgroundScope?, read pixel_snap:boolean?, read decorative_overlay:boolean?,
}
export type UiRetainedImageBatchNode = {
    -- rect is the stage clip/layout bound; it never translates the resource.
    read kind:"image_batch", read id:string, read rect:UiRect, read content:string,
    read transform:UiImageTransform?, read background_for:UiBackgroundScope?, read pixel_snap:boolean?, read decorative_overlay:boolean?,
}
export type UiImageBatchNode = UiInlineImageBatchNode | UiRetainedImageBatchNode
export type UiPanelNode = UiPlacement & {
    read kind: "panel", read id: string, read style: UiStyle?, read background_for: UiBackgroundScope?,
}
-- A component that follows an entity (a name plate over a walking person): it and its
-- children are authored as if the followed point (the entity's position plus x, y
-- world units) were at the stage centre (50, 50), and hosts move them with it each
-- frame. No interactive nodes or nested follow inside; a missing entity hides it.
-- Previews inspect it where it is drawn.
export type UiFollow = {read entity: string, read x: number?, read y: number?}
export type UiComponentNode = UiPlacement & {
    -- Grouping does not transform read children: their coordinates remain in the
    -- current stage/scroll space, with no relative-placement or style inheritance.
    read kind: "component", read id: string, read component: string, read children: UiReadArray<UiNode>?,
    read follow: UiFollow?,
}
-- Engine-managed virtual handles are a readonly public view of helper-owned live state.
-- They are not immutable reusable-subtree grants.
export type UiVirtualItems = {read keys:UiReadArray<string>,read row_height:number,read column_width:number,read columns:number,read gap_x:number,read gap_y:number,read revision:number,read first:number,read last:number}
export type UiScrollNode = UiPlacement & {
    read kind: "scroll_view", read id: string, read viewport: UiViewport?,
    read scroll: {read axis: string?, read enabled: boolean?, read inertia: boolean?, read deceleration: number?, read reset_key: string?, read wheel_rect: UiRect?, read virtual_items: UiVirtualItems?},
    read children: UiReadArray<UiNode>?,
}
export type UiNode = UiInputRegionNode | UiTextInputNode | UiTextNode | UiButtonNode | UiSliderNode | UiComboBoxNode
    | UiImageNode | UiImageBatchNode | UiPanelNode | UiComponentNode | UiScrollNode
-- A screen is itself a node that holds the page: children needs at least one
-- node. ui.setRoot refuses an empty screen with UI_SCREEN_EMPTY.
export type UiScreen = {read kind: "screen", read id: string, read node: string, read children: UiReadArray<UiNode>, read budget: UiBudget?}
-- @unone/ui: pure constructors and explicitly selected declarative layout.
-- create snapshots these defaults; leaf overrides win, padding merges per edge.
export type UiComponentsTheme = {
    read text_input: UiStyle?,
    read text: UiStyle?, read button: UiStyle?, read panel: UiStyle?, read image: UiStyle?,
    read slider: UiStyle?, read combobox: UiStyle?,
}
export type UiComponentTextProps = UiPlacement & {
    read id: string, read text: string?, read style: UiStyle?,
}
export type UiComponentInputRegionProps = UiPlacement & {
    read id: string, read action: string, read share_pointer: boolean?,
}
export type UiComponentTextInputProps = UiPlacement & {
    read id: string, read text: string?, read placeholder: string?, read max_length: number?,
    read focused: boolean?, read enabled: boolean?, read style: UiStyle?,
}
export type UiComponentButtonProps = UiPlacement & {
    read id: string, read text: string?, read action: string, read style: UiStyle?,
}
-- Common invented value/binding props are absent; state belongs to the project.
-- Unknown fields and placement combinations still require runtime validation.
export type UiComponentSliderProps = UiPlacement & {
    read value: never?, read min: never?, read max: never?, read step: never?, read onChange: never?,
    read id: string, read text: string?, read action: string, read style: UiStyle?,
}
export type UiComponentComboBoxProps = UiPlacement & {
    read value: never?, read options: never?, read selected: never?, read onChange: never?,
    read id: string, read text: string?, read action: string, read expanded: boolean?, read style: UiStyle?,
}
export type UiComponentPanelProps = UiPlacement & {
    read id: string, read style: UiStyle?, read background_for: UiBackgroundScope?,
}
export type UiComponentImageProps = UiPlacement & {
    read id: string, read asset: string, read fit: ("contain" | "cover" | "stretch")?,
    read alt: string?, read slice: UiSlice?, read style: UiStyle?, read background_for: UiBackgroundScope?,
}
-- Constructors borrow inputs and return recursively frozen ordinary nodes.
export type UiInlineImageBatchProps = {
    read id:string, read rect:UiRect, read quads:UiReadArray<UiImageQuad>,
    read background_for:UiBackgroundScope?, read content:never?, read transform:never?,
    -- Optional physical-pixel edge rounding, ties away from zero; clip/UV unchanged.
    read pixel_snap:boolean?,
    -- Explicit image-only transient overlay; authored paint order is unchanged.
    read decorative_overlay:boolean?,
}
export type UiRetainedImageBatchProps = {
    read id:string, read rect:UiRect, read content:string,
    read transform:UiImageTransform?, read background_for:UiBackgroundScope?, read quads:never?,
    -- true requires b=c=0; negative/zero a/d are allowed, collapsed quads skip.
    read pixel_snap:boolean?,
    -- Explicit image-only transient overlay; authored paint order is unchanged.
    read decorative_overlay:boolean?,
}
export type UiComponentImageBatchProps = UiInlineImageBatchProps | UiRetainedImageBatchProps
export type UiComponentSurface = {
    read kind: "panel", read style: UiStyle?,
} | {
    read kind: "image", read asset: string, read fit: ("contain" | "cover" | "stretch")?,
    read alt: string?, read slice: UiSlice?, read style: UiStyle?,
}
export type UiComponentProps = UiPlacement & {
    read id: string, read component: string, read children: UiReadArray<UiNode>?, read surface: UiComponentSurface?,
    read follow: UiFollow?,
}
export type UiComponentScreenProps = {
    read id: string, read node: string, read children: UiReadArray<UiNode>, read budget: UiBudget?,
}
-- Layout lengths use normalized stage units per axis, like rect/viewport.
-- They are NOT font/anchor vertical units. No intrinsic text measurement.
-- A recursive record preserves contextual literal inference in strict Luau.
-- The factory validates kind-dependent fields (grid columns, slot children,
-- root sizing) and reports UI_LAYOUT_* errors before publishing anything.
export type UiLayoutNode = {
    id: string, kind: "slot" | "row" | "column" | "grid",
    size: number?, grow: number?, children: {UiLayoutNode}?,
    gap: number?, padding: UiInsets?, columns: number?,
    rect: never?, style: never?, flex: never?, wrap: never?, direction: never?,
}
export type UiResponsiveVariant<T> = {
    name: string, minAspect: number, layout: UiLayoutNode, values: T,
}
export type UiResponsiveLayoutOptions<T> = {
    space: ("stage" | "scroll")?, variants: {UiResponsiveVariant<T>},
    onResize: never?, breakpoints: never?,
}
export type UiResponsiveLayoutResult<T> = {
    variant: string, values: T,
    -- Fresh canonical copies; stage rect is y-up, scroll rect is y-down.
    rect: (id: string) -> UiRect,
    -- Top-left/y-down in either space; suitable for ScrollView viewport.
    viewport: (id: string) -> UiViewport,
}
export type UiResponsiveLayout<T> = {
    -- Pure: highest minAspect <= viewport.aspect, fallback first (minAspect=0).
    -- Stage bounds stay inside 0..100; scroll bounds may extend beyond 100.
    resolve: (viewport: {read aspect: number}, bounds: UiViewport?) -> UiResponsiveLayoutResult<T>,
}
export type UiComponentKit = {
    inputRegion: (props: UiComponentInputRegionProps) -> UiInputRegionNode,
    textInput: (props: UiComponentTextInputProps) -> UiTextInputNode,
    -- Create once with authored groups/thresholds; resolve each View for reflow.
    createResponsiveLayout: <T>(options: UiResponsiveLayoutOptions<T>) -> UiResponsiveLayout<T>,
    -- Preferred complete numeric slider: reusable state plus semantic host capture.
    createSlider: (options: UiSliderOptions) -> UiSliderControl,
    text: (props: UiComponentTextProps) -> UiTextNode,
    button: (props: UiComponentButtonProps) -> UiButtonNode,
    slider: (props: UiComponentSliderProps) -> UiSliderNode,
    combobox: (props: UiComponentComboBoxProps) -> UiComboBoxNode,
    panel: (props: UiComponentPanelProps) -> UiPanelNode,
    image: (props: UiComponentImageProps) -> UiImageNode,
    imageBatch: (props: UiComponentImageBatchProps) -> UiImageBatchNode,
    component: (props: UiComponentProps) -> UiComponentNode,
    screen: (props: UiComponentScreenProps) -> UiScreen,
    -- Same engine-owned live helpers as UiApi. Scroll content is local
    -- top-left/y-down; the viewport uses left/top/width/height.
    scrollView: (options: UiScrollOptions) -> UiScrollNode,
    virtualList: <T>(options: UiVirtualOptions<T>) -> UiScrollNode,
    virtualGrid: <T>(options: UiVirtualGridOptions<T>) -> UiScrollNode,
    id: (instanceId: string, role: string) -> string,
    composeStyle: (base: UiStyle?, override: UiStyle?) -> UiStyle,
}
export type UiComponentsInfo = {
    name: string, version: string, kind: string, entry: string,
    api: string, license: string, declared: boolean,
}
-- Direct constructors use default styles. create(theme) supplies the same
-- constructor methods with explicitly authored per-kind style defaults.
export type UiComponentsApi = UiComponentKit & {
    info: () -> UiComponentsInfo,
    create: (theme: UiComponentsTheme?) -> UiComponentKit,
    composeStyle: (base: UiStyle?, override: UiStyle?) -> UiStyle,
    id: (instanceId: string, role: string) -> string,
}
export type UiViewport = {read left: number, read top: number, read width: number, read height: number}
export type UiScrollOptions = {
    id: string, viewport: UiViewport, content: UiReadArray<UiNode>?,
    axis: ("vertical" | "horizontal" | "both")?, enabled: boolean?,
    resetKey: string?, wheelRect: UiViewport?,
    inertia: boolean?, deceleration: number?,
}
-- Give T your project row type to check keys and render callbacks.
-- Bare options keep the legacy any default for existing projects.
export type UiVirtualOptions<T = any> = {
    id: string, viewport: UiViewport, items: {T}, key: string | ((T, number) -> string),
    rowHeight: number, gapY: number?,
    renderItem: (T, number, string) -> UiReadArray<UiNode>,
    enabled: boolean?, resetKey: string?, wheelRect: UiViewport?,
    inertia: boolean?, deceleration: number?,
}
export type UiVirtualGridOptions<T = any> = UiVirtualOptions<T> & {
    columns: number, columnWidth: number, gapX: number?,
}

-- One source texture and one node. Border pixels / pixels_per_unit become
-- vertical design units; optional source is a y-down pixel crop, not UI rect.
export type UiSlice = {
    read left: number, read top: number, read right: number, read bottom: number,
    read pixels_per_unit: number,
    read source: {read x: number, read y: number, read width: number, read height: number}?,
}
export type UiBudget = {read max_nodes: number}

export type SaveApi = {
    set: (value: ObservationValue) -> (),
    get: () -> ObservationValue,
}

export type AnimationOptions = {
    asset: string?,
    loop: boolean?,
    speed: number?,
}

-- Semantic skeletal animation state. The engine stores the selection; the
-- host runs the Spine runtime. Requires system "spine".
export type AnimationApi = {
    play: (id: string, name: string, options: AnimationOptions?) -> (),
    stop: (id: string) -> (),
}

export type EffectOptions = {
    x: number?,
    y: number?,
    scale: number?,
    rotation: number?,
}

-- Semantic effect events. The engine stores live instances; the host runs the
-- Effekseer runtime. Requires system "effekseer".
export type EffectApi = {
    spawn: (asset: string, options: EffectOptions?) -> string,
    stop: (handle: string) -> boolean,
}

export type AudioOptions = {
    volume: number?,
    speed: number?,
    category: string?,
    x: number?,
    y: number?,
    -- Attach the sound to an entity; the engine keeps it on that entity and
    -- stops it when the entity is gone.
    entity: string?,
    -- Left (-1) to right (1).
    pan: number?,
}

-- What audio.set changes on a live source. Anything left out stays.
export type AudioChange = {
    volume: number?,
    speed: number?,
    pan: number?,
    x: number?,
    y: number?,
}

-- Semantic audio requests. The engine owns which sound starts, which one a
-- category switch stops, and the exact frame a fade ends; the host decodes and
-- mixes. Requires system "audio".
export type AudioApi = {
    play: (asset: string, options: AudioOptions?) -> string,
    loop: (asset: string, options: AudioOptions?) -> string,
    -- A clip played once that the game keeps hold of: it can be changed and
    -- stopped while it plays, and is live until audio.stop.
    voice: (asset: string, options: AudioOptions?) -> string,
    set: (handle: string, change: AudioChange) -> boolean,
    stop: (handle: string) -> boolean,
    stopAll: () -> number,
    pause: (handle: string) -> boolean,
    resume: (handle: string) -> boolean,
    pauseAll: () -> number,
    resumeAll: () -> number,
    setMasterVolume: (volume: number) -> (),
    getMasterVolume: () -> number,
    setCategoryVolume: (category: string, volume: number) -> (),
    getCategoryVolume: (category: string) -> number,
}

-- Uniform size of one play: offsets, motion, turbulence and particle sizes scale together.
-- rotation turns the play about +Z in radians (anticlockwise on screen): offsets, launch velocities and
-- particle rotation turn with it, gravity stays in world space.
-- tint (0..1 each) multiplies the colour of every particle of the play; its alpha stays as authored.
export type ParticlePlayOptions = {scale: number?, rotation: number?, tint: {r: number, g: number, b: number}?}
export type ParticleApi = {
    -- Packed f32le xyz positions, copied at submission. One stoppable batch handle.
    play_batch: (effect: string, positions: buffer, seed: number?, options: ParticlePlayOptions?) -> string,
    -- Update where new births appear. Existing particles remain in world space, unless their emitter is "space": "local".
    move: (handle: string, position: Vec3) -> boolean,
    -- End an emitter now and allow its existing particles to fade naturally.
    finish: (handle: string) -> boolean,
    -- Other particle fields are authored in scene particle_effects and validated against particle.schema.json.
    -- An effect authored with "layer": "overlay" is drawn over the whole UI; its unit is 1 % of the stage's height.
    stats: () -> {active_handles: number, max_handles: number, reserved_particles: number, max_particles: number, live_particles: number},
    play: (effect: string, position: Vec3, seed: number?, options: ParticlePlayOptions?) -> string,
    stop: (handle: string) -> boolean,
}

export type DebugTab = {id: string, label: string}
export type DebugControl =
    {kind: "button", id: string, tab: string, label: string}
    | {kind: "label", id: string, tab: string, text: string}
    | {kind: "checkbox", id: string, tab: string, label: string, checked: boolean}
export type DebugApi = {
    enabled: boolean,
    registerTab: (tab: DebugTab) -> (),
    register: (control: DebugControl, callback: ((value: boolean?) -> ())?) -> (),
    set: (id: string, value: string | boolean) -> (),
}
-- Wall-clock measurements kept with the host (game perf, run --json): nothing
-- is returned to the game, so profiling never changes a run. Spans include the
-- spans nested in them; the measured function cannot yield.
export type ProfileApi = {
    -- Run fn, record its time and Luau heap growth under name, return its results.
    span: <T...>(name: string, fn: () -> T...) -> T...,
    -- Add n (default 1) to a per-frame counter.
    count: (name: string, n: number?) -> (),
    -- Declare a milestone the game defines (e.g. "city.interactive"); hosts record when it is presented.
    mark: (name: string) -> (),
}
export type JobsApi = {
    schedule: (operation: string, options: {every_ticks: number, times: number?}, prepare: (api: any, occurrence: number) -> buffer, apply: (api: any, output: buffer, occurrence: number) -> ()) -> string,
    register: (id: string, source: string) -> (),
    submit: (operation: string, input: buffer) -> string,
    take: (handle: string) -> buffer,
    cancel: (handle: string) -> (),
    reset: () -> (),
}
export type ShaderUniform = number | {number}
-- Opaque VM-local resource; a table with an id is not a valid handle.
export type SpriteResource = {read id: string}
export type SpriteResourceStatus = {
    state: "loading" | "ready" | "error" | "released", epoch: number, bytes: number, error: string?,
}
export type SpriteAppearance = {
    transform: Transform2D, size: Vec2?, visible: boolean?, layer: number?,
    sheet: SpriteSheet?, frame: number?, uniforms: {[string]: ShaderUniform}?,
    opacity: number?, flip_x: boolean?, order: number?,
}
export type SpriteCommitStatus = {
    requestedRevision: number, submittedRevision: number?,
    state: "none" | "pending" | "submitted" | "error", epoch: number, error: string?,
}
export type SpriteApi = {
    prepare: (assetId: string, materialId: string?) -> SpriteResource,
    status: (resource: SpriteResource) -> SpriteResourceStatus,
    -- nil while not prepared; a revision is accepted intent, not a GPU submission receipt.
    commit: (entityId: string, resource: SpriteResource, appearance: SpriteAppearance) -> number?,
    getCommit: (entityId: string) -> SpriteCommitStatus,
    release: (resource: SpriteResource) -> (),
}
export type ShaderApi = {
    setMaterial: (entityId: string, materialId: string) -> (),
    clearMaterial: (entityId: string) -> (),
    setUniform: (materialId: string, name: string, value: ShaderUniform) -> (),
    -- What a declared mesh sampler reads; nil unbinds (the sampler reads zero).
    setTexture: (materialId: string, sampler: string, source: ShaderTextureSource?) -> (),
}
export type ShaderTextureSource = {asset: string} | {data: string}
-- Texels are little-endian: rgba8 4 bytes (read 0..1), r32i/r32f 4 bytes, rgba32i/rgba32f 16 bytes.
export type DataTextureFormat = "rgba8" | "r32i" | "rgba32i" | "r32f" | "rgba32f"
export type DataTexture = {width: number, height: number, format: DataTextureFormat, data: buffer}
export type DataTextureRegion = {x: number, y: number, width: number, height: number, data: buffer}
export type TextureApi = {
    -- Creates or replaces a runtime data texture; identical texels keep its revision.
    set: (id: string, texture: DataTexture) -> (),
    -- Replaces one rectangle of texels.
    update: (id: string, region: DataTextureRegion) -> (),
    -- Fails while a material sampler is bound to it.
    remove: (id: string) -> (),
}

-- Generic geometry only. Coordinates are packed f32 xyz triples, independent of entities.
export type EngineDiagnosticRecovery = {
    action: string,
    retry: "after_correction" | "next_tick" | "after_release" | "new_session" | "none",
    [string]: ObservationValue,
}
export type EngineDiagnosticContext = {
    frame: number, index: number?, ticket: number?,
    [string]: ObservationValue,
}
export type EngineDiagnostic = {
    api_version: number, code: string, operation: string, message: string,
    path: string?, actual: ObservationValue?, expected: ObservationValue?,
    recovery: EngineDiagnosticRecovery, recoverable: boolean, terminal: boolean,
    context: EngineDiagnosticContext,
    [string]: ObservationValue,
}
export type SpatialLimits = {
    indices: number, bodies: number, bodies_per_index: number,
    queries_per_batch: number, hits_per_query: number, coordinate_abs: number,
    submissions_per_tick: number, tickets: number, safe_integer: number,
    [string]: ObservationValue,
}
export type SpatialInfo = {
    api_version: number, backend: string, external: boolean,
    delivery: "next_tick", packed_format: "USB1", operations: {string},
    indices: number, bodies: number, tickets: number, pending: number, fault: string?,
    limits: SpatialLimits,
    [string]: ObservationValue,
}
export type SpatialBody = {
    id: number, position: {number}, radius: number,
    category: number?, previous_position: {number}?,
}
export type SpatialNearestQuery = {
    kind: "nearest", point: {number}, max_distance: number,
    mask: number?, exclude_id: number?,
}
export type SpatialOverlapQuery = {
    kind: "overlap_sphere", center: {number}, radius: number,
    mask: number?, exclude_id: number?,
}
export type SpatialSweepQuery = {
    kind: "sweep_sphere", from: {number}, to: {number}, radius: number,
    mask: number?, exclude_id: number?,
}
export type SpatialQuery = SpatialNearestQuery | SpatialOverlapQuery | SpatialSweepQuery
export type SpatialHit = {
    id: number, distance: number, fraction: number,
    point: {number}, normal: {number},
    [string]: ObservationValue,
}
export type SpatialQueryResult = {hits: {SpatialHit}, [string]: ObservationValue}
export type SpatialBatchResult = {
    version: number, results: {SpatialQueryResult}, [string]: ObservationValue,
}
export type SpatialExecutionPhases = {
    preparation: number?, queue_wait: number?,
    validation: number?, packing: number?, upload: number?, encode_submit: number?,
    readback_wait: number?, decode: number?, cpu_execute: number?, gpu_kernel: number?,
    [string]: ObservationValue,
}
export type SpatialExecutionProfile = {
    clock: string, total_ms: number, phases_ms: SpatialExecutionPhases,
    gpu_kernel_unavailable_reason: string?, upload_bytes: number, readback_bytes: number,
    [string]: ObservationValue,
}
export type SpatialManagerTimings = {
    snapshot: number, validation: number, result_validation: number, result_apply: number,
    [string]: ObservationValue,
}
export type SpatialProfileTotals = {
    submitted_batches: number, completed_batches: number, cancelled_tickets: number, failed_batches: number,
    bodies: number, queries: number, pair_tests_upper_bound: number, returned_hits: number,
    input_body_bytes: number, upload_bytes: number, readback_bytes: number,
    manager_ms: SpatialManagerTimings, executor_ms: number, executor_phases_ms: SpatialExecutionPhases,
    executor_samples: number, executor_wall_samples: number,
    [string]: ObservationValue,
}
export type SpatialProfileBatch = {
    ticket: number, version: number, bodies: number, queries: number,
    pair_tests_upper_bound: number, returned_hits: number, manager_ms: SpatialManagerTimings,
    executor_ms: number?, executor: SpatialExecutionProfile?, executor_unavailable_reason: string?,
    [string]: ObservationValue,
}
export type SpatialBindingSample = {
    operation: string, success: boolean, input_decode_ms: number, output_encode_ms: number,
    index: number?, ticket: number?,
    [string]: ObservationValue,
}
export type SpatialBindingProfile = {
    clock: string, scope: string, calls: number, failed_calls: number,
    input_decode_ms: number, output_encode_ms: number, last: SpatialBindingSample?,
    [string]: ObservationValue,
}
export type SpatialProfile = {
    api_version: number, backend: string, clock: string, scope: string,
    limits: {retained_completed_batches: number, counter_max: number, [string]: ObservationValue},
    totals: SpatialProfileTotals, last: SpatialProfileBatch?, bindings: SpatialBindingProfile,
    [string]: ObservationValue,
}
export type SpatialApi = {
    pack: (bodies: {SpatialBody}) -> buffer,
    create: (bodies: {SpatialBody} | buffer) -> number,
    update: (index: number, bodies: {SpatialBody} | buffer) -> number,
    destroy: (index: number) -> (),
    -- Submit/take/cancel during update; take is legal starting the next tick.
    submit: (index: number, queries: {SpatialQuery}) -> number,
    take: (ticket: number) -> SpatialBatchResult,
    cancel: (ticket: number) -> (),
    info: () -> SpatialInfo,
    -- Latest structured failure; retained across successful calls, reset on successful reload.
    lastDiagnostic: () -> EngineDiagnostic?,
    -- Detached wall-clock diagnostics; excluded from replay unless explicitly published.
    profile: () -> SpatialProfile,
}

-- Opt-in, demand-sampled runtime-origin elapsed milliseconds; never a fixed-dt alias.
export type HostTimeApi = {
    sample: (tag: string) -> number,
}

-- Immutable bytes are ordinary buffers made read-only: read them with
-- buffer.read*. A span is itself a frozen buffer with independent logical bounds.
-- Writes through any guest alias or supported safe host buffer writer fail.
export type BytesApi = {
    -- Make the buffer read-only in place, for good; returns it.
    freeze: (data: buffer) -> buffer,
    isFrozen: (data: buffer) -> boolean,
    -- A frozen copy of a range; a whole frozen buffer is returned as is.
    snapshot: (data: buffer, offset: number?, length: number?) -> buffer,
    -- Zero-copy bounded view; data must already be frozen. Pins the whole backing.
    span: (data: buffer, offset: number, length: number) -> buffer,
    -- Direct content comparisons; no temporary payload/string/view or positive memo.
    equals: (left: buffer, right: buffer) -> boolean,
    equalsRange: (left: buffer, leftOffset: number, right: buffer, rightOffset: number, length: number) -> boolean,
    yuv420ToRgba: (y: buffer, yStride: number, u: buffer, v: buffer, uvStride: number, width: number, height: number, out: buffer) -> (),
}

-- Data assets are manifest entries of kind "data". encoding.decoder names the
-- loader: built-in "bytes" (frozen buffer, the default), "text" or "json"
-- (deep-frozen tables), or one registered at runtime.
export type AssetLoader = (data: buffer, id: string) -> any
export type AssetsApi = {
    -- Web pack hint only. No hold, decode or receipt.
    fetchBundle: (name: string) -> (),
    request: (id: string) -> (),
    status: (id: string) -> {state: "idle" | "loading" | "ready" | "failed", error: string?},
    release: (id: string) -> (),
    -- Decode once with the manifest's loader; later calls return the same
    -- frozen value.
    load: (id: string) -> any,
    -- Add or replace a loader; values it decoded are decoded again on next load.
    registerLoader: (name: string, loader: AssetLoader) -> (),
    -- Named groups of pictures and sounds, and individual texture IDs listed in the
    -- plan's streamable array (player.image-assets.json).
    groups: ImageGroupsApi,
    -- Older names of the same table, with the same requests and owners.
    imagePreloads: ImageGroupsApi,
    imageGroups: ImageGroupsApi,
}

-- Presentation only: requests and reports never enter World or its digest.
-- "unsupported" means no host holds groups here (CLI, previews, a Web export
-- without a published plan). A sound counts in total, ready and bytes like a picture.
export type ImageGroupState = "idle" | "loading" | "ready" | "error" | "unloaded" | "unsupported"
export type ImageGroupRequest = "preload" | "load" | "unload"
export type ImageGroupStatus = {
    name: string,
    -- The host's last report (one round trip behind a new request).
    state: ImageGroupState,
    -- The game's latest call for this group; nil before any.
    requested: ImageGroupRequest?,
    -- Distinct pictures and sounds, and how many are decoded; 0 before the host reports.
    total: number,
    ready: number,
    -- Memory the group holds: width * height * 4 per picture, plus its sounds.
    bytes: number,
    error: string?,
}
export type ImageGroupsApi = {
    -- Request another attempt after a held group reports an error.
    retry: (name: string) -> (),
    -- Atomically replace a named screen/system's holds. Shared selectors keep the strongest demand. Up to 4096 distinct selectors can be held.
    setOwner: (owner: string, desired: {[string]: "preload" | "load"}) -> (),
    -- Idempotent. Drops only this owner's holds, leaving other owners and direct requests intact.
    releaseOwner: (owner: string) -> (),
    -- Diagnostic snapshot of named owners holding this group; direct requests are separate.
    owners: (selector: string) -> {[string]: "preload" | "load"},
    -- Decode in the background and hold until unload.
    preload: (name: string) -> (),
    -- Hold as the current working set (promotes a preload without decoding again).
    load: (name: string) -> (),
    -- Release what no other group, scene or drawn image still uses.
    unload: (name: string) -> (),
    status: (name: string) -> ImageGroupStatus,
}

-- Passes declared in project.unone.json render_pipeline (scene, ao, fog, bloom,
-- tonemap, grade, vignette, fxaa, namespaced extensions, projected, ui). Order is fixed by the
-- declaration; switches and params change at runtime.
export type RenderParam = number | boolean | string
export type RenderPassState = { id: string, kind: string, enabled: boolean, params: {[string]: RenderParam} }
export type RenderApi = {
    -- Merge params into a declared pass and/or switch it; invalid changes leave it as it was.
    setPass: (id: string, change: { enabled: boolean?, params: {[string]: RenderParam}? }) -> (),
    getPass: (id: string) -> RenderPassState,
}

-- Scene lighting (docs/lighting.md): ambient, one sun with optional shadows,
-- up to eight point lights. Colours are "#rrggbb"; intensity 1 is full light.
export type AmbientLight = { color: string?, intensity: number? }
export type HemisphereLight = { sky: string?, ground: string?, intensity: number? }
-- map: a data asset id whose source is an .hdr panorama; lights materials.
export type Environment = { map: string, intensity: number?, rotation: number?, background: boolean? }
export type Shadows = { size: number?, distance: number?, bias: number? }
export type SunLight = { direction: Vec3, color: string?, intensity: number?, shadows: Shadows? }
export type PointLight = { position: Vec3, color: string?, intensity: number?, range: number? }
export type Lighting = { ambient: AmbientLight?, hemisphere: HemisphereLight?, environment: Environment?, sun: SunLight?, points: {PointLight}? }
-- A surface material (docs/materials.md): colour multiplies the mesh texture,
-- metallic and roughness 0..1, emissive glow. mesh3d.material names one.
export type Material = { color: string?, metallic: number?, roughness: number?, emissive: string?, emissive_intensity: number? }
export type MaterialApi = {
    -- Add or replace a named material; invalid ones leave it as it was.
    set: (name: string, material: Material) -> (),
    -- A copy with defaults filled in, or nil when no such material exists.
    get: (name: string) -> Material?,
}
export type LightingApi = {
    -- Replace the scene lighting; nil turns lighting off (unlit 3D). Invalid lighting leaves it as it was.
    set: (lighting: Lighting?) -> (),
    -- A copy with every default filled in, or nil when the scene is unlit.
    get: () -> Lighting?,
}

export type NetworkApi = {
    open: (options: {room: string, url: string?}) -> (),
    send: (data: string) -> (),
    close: () -> (),
}

export type EngineApi = {
    assets: AssetsApi,
    sprite: SpriteApi,
    render: RenderApi,
    lighting: LightingApi,
    material: MaterialApi,
    bytes: BytesApi,
    network: NetworkApi,
    hostTime: HostTimeApi,
    application: ApplicationApi,
    spatial: SpatialApi,
    shader: ShaderApi,
    jobs: JobsApi,
    instances3d: Instances3DApi,
    projected: ProjectedApi,
    heightfield: HeightfieldApi,
    geometry3d: Geometry3DApi,
    fx: FxApi,
    tween: TweenApi,
    texture: TextureApi,
    debug: DebugApi,
    profile: ProfileApi,
    particle: ParticleApi,
    entity: EntityApi,
    input: InputApi,
    random: RandomApi,
    physics: PhysicsApi,
    physics3d: Physics3DApi,
    camera: CameraApi,
    -- Deprecated compatibility namespace; new code uses camera.*.
    camera3d: Camera3DApi,
    observation: ObservationApi,
    ui: UiApi,
    save: SaveApi,
    animation: AnimationApi,
    effect: EffectApi,
    audio: AudioApi,
    log: (message: string) -> (),
}


-- Optional diagnostics adapter read from the returned Game table; see docs/diagnostics-replay.md.
export type GameReplayAdapter = {
    id: string,
    version: string,
    restore: ((capture: ObservationValue, api: EngineApi) -> boolean)?,
    inspect: ((context: { tick: number }, api: EngineApi) -> ObservationValue)?,
    compatible: ((versions: ObservationValue, api: EngineApi) -> boolean)?,
}

export type Game = {
    start: (api: EngineApi) -> (),
    update: (api: EngineApi, dt: number) -> (),
    -- Called on a successful hot reload with the candidate API; may update the world.
    onReload: ((api: EngineApi) -> ())?,
    -- Rollback checkpoints (docs/rollback.md): both or neither. saveState returns
    -- the Luau state update reads as plain data; loadState takes it back.
    saveState: ((api: EngineApi) -> ObservationValue)?,
    loadState: ((api: EngineApi, state: ObservationValue) -> ())?,
    replay: GameReplayAdapter?,
}
-- END UNONE API TYPES

local Scenes = require("./scenes")
local Game = {}
local controller: Scenes.Controller

function Game.start(api: EngineApi)
	local kit = api.ui.components.create({
		text={font_size=7, font_weight=700, color={1,0.94,0.78,1}},
		button={font_size=3.2, font_weight=700, background={1,0.77,0.45,1}, color={0.11,0.1,0.19,1}},
	})
	local function show(race: boolean)
		local title = "COAST RUN"
		if race then
			local km = buffer.readu8(api.assets.load("data://track/length"), 0)
			title = "BAY ROAD  /  " .. km .. " KM"
		end
		api.ui.setRoot(kit.screen({id="trip", node="trip", children={
			kit.image({id="view", rect={x=0,y=0,width=100,height=100}, fit="cover",
				asset=if race then "texture://coast" else "texture://garage", background_for={screen=true}}),
			kit.text({id="name", rect={x=8,y=65,width=84,height=16}, text=title}),
			kit.button({id="go", rect={x=37,y=14,width=26,height=11}, action="ChangeScene",
				text=if race then "Back to garage" else "Drive the coast"}),
		}}))
	end
	-- The source runner sees the original manifest and no generated asset.
	local ok, plan = pcall(api.assets.load, "data://unone/scenes")
	if not ok then
		assert(string.find(tostring(plan), "ASSET_ID_NOT_DECLARED", 1, true), tostring(plan))
		plan = {start="menu", bundles={garage={}, coast={}, routes={"texture://coast","data://track/length"}},
			scenes={menu={bundles={"garage"}, next={"race"}, fetch={"routes"}}, race={bundles={"coast"}, next={"menu"}}}}
	end
	controller = Scenes.create(api, {
		enter={menu=function() show(false) end, race=function() api.audio.play("audio://beep"); show(true) end},
		cover=function(k)
			if k == 0 then show(controller.current() == "race") end
			if k > 0 then
				api.ui.setRoot(kit.screen({id="loading",node="loading",children={
					kit.panel({id="shade",rect={x=0,y=0,width=100,height=100},style={background={0.08,0.07,0.17,k}}}),
				}}))
			end
		end,
	}, if ok then nil else plan)
	controller.open(plan.start)
	controller.update(0)
end

function Game.update(api: EngineApi, dt: number)
	if not controller.busy() and api.input.wasPressed("ChangeScene") then
		if controller.current() == "menu" then
			controller.open("race", {assets={"texture://coast", "data://track/length"}})
		else
			controller.open("menu")
		end
	end
	controller.update(dt)
end

return Game
