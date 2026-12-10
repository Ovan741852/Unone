//! The `api.physics` and `api.physics3d` descriptors. Their bindings are in
//! runtime/bindings/physics.rs.

use super::{descriptor, parameter};
use crate::api::ApiDescriptor;

pub(super) fn sweep_sphere() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "physics3d.sweepSphere",
            "physics3d",
            "Query the earliest continuous sphere contact along a 3D segment against moving sphere targets.",
            "For fast objects that must not tunnel through colliders between frames.",
            "Velocity, integration, gravity, damage, lifetime and collision response belong to Luau; this query does not move entities.",
            vec![parameter(
                "request",
                "table",
                "Exactly {from:Vec3,to:Vec3,radius:number,targets:{id:string,radius:number,previous_position:Vec3}[]}; target current centers come from their Transform3D. At most 1024 unique targets.",
            )],
            "nil or {id:string,fraction:number,point:Vec3,normal:Vec3}; fraction in [0,1]; lexical id breaks equal-time ties.",
            vec!["Read 3D transforms; no mutation"],
            "Sweeps relative linear motion over the supplied endpoints; initial overlap returns fraction zero. Radii are explicit world units, not inferred from meshes.",
            vec![
                "PHYSICS3D_REQUEST_INVALID for invalid or unknown request fields",
                "Target missing Transform3D",
                "Disabled physics3d system",
            ],
            "local hit=api.physics3d.sweepSphere({from=p,to=q,radius=0.1,targets={{id=\"target\",radius=0.5,previous_position=old}}})",
            vec!["entity.getTransform3D", "entity.setTransform3D"],
        ),
    ]
}

pub(super) fn physics2d() -> Vec<ApiDescriptor> {
    vec![
        descriptor(
            "physics.applyImpulse",
            "physics",
            "Apply one instantaneous impulse to a dynamic RigidBody2D.",
            "When a launch, collision reaction, or one-time momentum change is needed.",
            "For continuous per-frame acceleration, do not disguise force as impulse; that would make it timestep-dependent.",
            vec![
                parameter("id", "string", "An Entity id with a dynamic RigidBody2D."),
                parameter(
                    "impulse",
                    "Vec2",
                    "The x and y impulse as a mass-independent change in momentum.",
                ),
            ],
            "(): no additional data on success.",
            vec!["Modify Rust-owned physics velocity"],
            "Changes velocity immediately during the current script update; gravity, position integration, and collisions run in the fixed physics step after this update.",
            vec![
                "The Entity does not exist or has no RigidBody2D",
                "A static body cannot receive an impulse",
                "UI_PURE_VIEW inside renderItem",
            ],
            "api.physics.applyImpulse(\"bird\", { x = 12, y = 8 })",
            vec!["entity.getVelocity", "entity.setVelocity"],
        ),
    ]
}

pub(super) fn physics3d() -> Vec<ApiDescriptor> {
    [
        ("getBody","id:string","Read immutable authored collider and body settings. Current velocity/pose comes from snapshot; definition_digest avoids repeating large mesh arrays every frame."),
        ("addBody","id:string, body:Body3D (game schema body3d)","Attach a sphere, box, capsule, convex or static trimesh rigid body to an existing Transform3D; shape dimensions are explicit world units."),
        ("removeBody","id:string","Remove a body, its collider and attached joints; leave the entity at its current pose."),
        ("setGravity","value:Vec3","Set scene gravity and wake dynamic bodies."),
        ("setVelocity","id:string, value:Vec3","Set dynamic linear velocity in world units per second."),
        ("setAngularVelocity","id:string, value:Vec3","Set dynamic angular velocity in world radians per second."),
        ("applyImpulse","id:string, value:Vec3","Apply an instantaneous world linear impulse and wake the dynamic body."),
        ("applyTorqueImpulse","id:string, value:Vec3","Apply an instantaneous world angular impulse and wake the dynamic body."),
        ("addForce","id:string, value:Vec3","Add a persistent world force; call clearForces to stop it."),
        ("addTorque","id:string, value:Vec3","Add persistent world torque; call clearForces to stop it."),
        ("clearForces","id:string","Clear persistent force and torque and wake the body."),
        ("teleport","id:string, pose:Pose3D","Set position and XYZ Euler rotation immediately, retain velocity and synchronize Transform3D; no sweep along the teleport path."),
        ("moveKinematic","id:string, pose:Pose3D","Set a kinematic body's next fixed-step pose; the solver derives velocity and pushes dynamic bodies."),
        ("raycast","request:Ray3D (game schema ray3d)","Query the closest collider along from/to using a spatial index; returns nil or id, fraction, point and normal."),
        ("castShape","request:Cast3D (game schema cast3d)","Sweep a convex shape at fixed orientation against indexed colliders; returns nil or id, fraction, world point and outward normal."),
        ("overlap","request:Overlap3D (game schema overlap3d)","Return sorted collider entity IDs intersecting a convex shape. Sensors excluded unless requested."),
        ("snapshot","none","Read 3D gravity, body poses/quaternions/velocities/sleep states, joint definitions and contact lifecycle without advancing time."),
        ("contacts","none","Read last completed step's sorted enter/stay/exit contact and sensor pairs; normal points from a toward b, exit has zero normal/impulse."),
        ("addJoint","id:string, joint:Joint3D (game schema joint3d)","Connect distinct bodies with fixed, spherical or limited revolute joints using local anchors; contacts disabled by default."),
        ("removeJoint","id:string","Remove a joint by ID and wake its connected bodies."),
    ].into_iter().map(|(name,args,purpose)|descriptor(
        &format!("physics3d.{name}"),"physics3d",purpose,
        "For opt-in 3D rigid-body games and AI physics inspection.",
        "Enable systems.physics3d. Gameplay rules, damage and effect selection remain in Lua. Physics owns registered transforms; use teleport/moveKinematic instead of setTransform3D.",
        if args=="none" {vec![]}else{vec![parameter("arguments","typed",args)]},
        match name {"getBody"=>"Body3D","snapshot"=>"Physics3D snapshot or nil","contacts"=>"Collision3D[]","raycast"|"castShape"=>"QueryHit3D or nil","overlap"=>"string[]",_=>"nil"},
        vec![if matches!(name,"getBody"|"snapshot"|"contacts"|"raycast"|"castShape"|"overlap") {"Read physics state; no implicit step"}else{"Change solver configuration/state; no implicit step"}],
        "Fixed 60 Hz, single-threaded Rapier enhanced-determinism. Snapshot is an observation, not a complete resumable solver save. Contacts are read on the following Game.update.",
        [vec!["SYSTEM_DISABLED","PHYSICS3D_BODY_MISSING","PHYSICS3D_REQUEST_INVALID for invalid or unknown fields","PHYSICS3D_OWNERSHIP"],
            if matches!(name,"getBody"|"snapshot"|"contacts") {vec![]} else {vec!["UI_PURE_VIEW inside renderItem"]}].concat(),
        "local state = api.physics3d.snapshot()",
        vec!["physics3d.snapshot","physics3d.contacts","physics3d.raycast"]
    )).collect()
}
