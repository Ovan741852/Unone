//! The preview's 3D debug geometry: every Transform3D entity as a box with
//! shaded faces, sorted far to near (painter's order) and projected to clip
//! space. No depth buffer and no gameplay-specific palette.
use unone_engine::{Camera3DData, Transform3DData, Vec3, WorldSnapshot};

/// A unit box's corners as signs of the half extents.
const CORNERS: [[f64; 3]; 8] = [
    [-1.0, -1.0, -1.0],
    [1.0, -1.0, -1.0],
    [1.0, 1.0, -1.0],
    [-1.0, 1.0, -1.0],
    [-1.0, -1.0, 1.0],
    [1.0, -1.0, 1.0],
    [1.0, 1.0, 1.0],
    [-1.0, 1.0, 1.0],
];
const FACES: [[usize; 4]; 6] = [
    [0, 1, 2, 3],
    [4, 7, 6, 5],
    [0, 4, 5, 1],
    [3, 2, 6, 7],
    [1, 5, 6, 2],
    [0, 3, 7, 4],
];
const FACE_SHADES: [f32; 6] = [0.72, 0.86, 1.0, 0.64, 0.90, 0.78];
const BOX_COLOR: [f32; 3] = [0.55, 0.65, 0.75];

/// A face's mean depth from the camera, a triangle of it, and its colour.
type Face = (f64, [Vec3; 3], [f32; 3]);

/// The visible boxes' triangles far to near, in clip space, with colours.
/// A triangle with a corner at or behind the camera's near limit is dropped.
pub(super) fn box_triangles(
    snapshot: &WorldSnapshot,
    camera: &Camera3DData,
    aspect: f64,
) -> Vec<([[f32; 2]; 3], [f32; 3])> {
    let mut faces = Vec::new();
    for entity in snapshot.entities.values() {
        let Some(transform) = &entity.transform3d else {
            continue;
        };
        if entity.mesh3d.as_ref().is_some_and(|mesh| !mesh.visible) {
            continue;
        }
        push_box_faces(&mut faces, transform, camera);
    }
    faces.sort_by(|left, right| {
        right
            .0
            .partial_cmp(&left.0)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    faces
        .into_iter()
        .filter_map(|(_, [a, b, c], color)| {
            Some(([project(camera, aspect, a)?, project(camera, aspect, b)?, project(camera, aspect, c)?], color))
        })
        .collect()
}

/// The transform's box as two triangles per face, each face with its own shade.
fn push_box_faces(faces: &mut Vec<Face>, transform: &Transform3DData, camera: &Camera3DData) {
    let half = [
        transform.scale.x * 0.5,
        transform.scale.y * 0.5,
        transform.scale.z * 0.5,
    ];
    let corners = CORNERS.map(|[x, y, z]| {
        let local = Vec3 {
            x: x * half[0],
            y: y * half[1],
            z: z * half[2],
        };
        add(transform.position, rotate_euler(local, transform.rotation))
    });
    for (indices, shade) in FACES.into_iter().zip(FACE_SHADES) {
        let [a, b, c, d] = indices.map(|index| corners[index]);
        let depth = (depth_from_camera(camera, a)
            + depth_from_camera(camera, b)
            + depth_from_camera(camera, c)
            + depth_from_camera(camera, d))
            * 0.25;
        let color = shade_color(BOX_COLOR, shade);
        faces.push((depth, [a, b, c], color));
        faces.push((depth, [a, c, d], color));
    }
}

/// A world point in clip space through the camera's perspective, or None at
/// or behind its near limit.
fn project(camera: &Camera3DData, aspect: f64, point: Vec3) -> Option<[f32; 2]> {
    let forward = normalize(sub(camera.target, camera.position))?;
    let right = normalize(cross(
        forward,
        Vec3 {
            x: 0.0,
            y: 1.0,
            z: 0.0,
        },
    ))?;
    let up = cross(right, forward);
    let relative = sub(point, camera.position);
    let depth = dot(relative, forward);
    if depth <= 0.05 {
        return None;
    }
    let f = 1.0 / (camera.fov_degrees.to_radians() * 0.5).tan();
    Some([
        (dot(relative, right) * f / aspect / depth) as f32,
        (dot(relative, up) * f / depth) as f32,
    ])
}

fn add(left: Vec3, right: Vec3) -> Vec3 {
    Vec3 {
        x: left.x + right.x,
        y: left.y + right.y,
        z: left.z + right.z,
    }
}

fn sub(left: Vec3, right: Vec3) -> Vec3 {
    Vec3 {
        x: left.x - right.x,
        y: left.y - right.y,
        z: left.z - right.z,
    }
}

fn dot(left: Vec3, right: Vec3) -> f64 {
    left.x * right.x + left.y * right.y + left.z * right.z
}

fn cross(left: Vec3, right: Vec3) -> Vec3 {
    Vec3 {
        x: left.y * right.z - left.z * right.y,
        y: left.z * right.x - left.x * right.z,
        z: left.x * right.y - left.y * right.x,
    }
}

fn normalize(value: Vec3) -> Option<Vec3> {
    let length = dot(value, value).sqrt();
    if length <= f64::EPSILON {
        None
    } else {
        Some(Vec3 {
            x: value.x / length,
            y: value.y / length,
            z: value.z / length,
        })
    }
}

fn shade_color(color: [f32; 3], factor: f32) -> [f32; 3] {
    [
        (color[0] * factor).min(1.0),
        (color[1] * factor).min(1.0),
        (color[2] * factor).min(1.0),
    ]
}

fn rotate_euler(point: Vec3, rotation: Vec3) -> Vec3 {
    let (sin_x, cos_x) = rotation.x.sin_cos();
    let (sin_y, cos_y) = rotation.y.sin_cos();
    let (sin_z, cos_z) = rotation.z.sin_cos();
    let around_x = Vec3 {
        x: point.x,
        y: point.y * cos_x - point.z * sin_x,
        z: point.y * sin_x + point.z * cos_x,
    };
    let around_y = Vec3 {
        x: around_x.x * cos_y + around_x.z * sin_y,
        y: around_x.y,
        z: -around_x.x * sin_y + around_x.z * cos_y,
    };
    Vec3 {
        x: around_y.x * cos_z - around_y.y * sin_z,
        y: around_y.x * sin_z + around_y.y * cos_z,
        z: around_y.z,
    }
}

fn depth_from_camera(camera: &Camera3DData, point: Vec3) -> f64 {
    let Some(forward) = normalize(sub(camera.target, camera.position)) else {
        return 0.0;
    };
    dot(sub(point, camera.position), forward)
}

