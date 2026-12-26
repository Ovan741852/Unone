//! What one picture draws of the runtime meshes (`api.geometry3d`): the copies its camera sees, and how detailed each
//! is. The one answer every player draws from: the native player asks as it draws, and the web runtime asks for the
//! page and publishes the result beside the world. Presentation only; the simulation never sees it.
use crate::{
    Camera3DData, GEOMETRY3D_INSTANCE_BYTES, Geometry3D, Geometry3DBillboard, Geometry3DBlend, Geometry3DBounds, Geometry3DLevel,
    Transform3DData,
};
use std::borrow::Cow;

/// A perspective camera and the shape of the picture it fills. A left-handed one sees the same copies: its host mirrors
/// the world and the camera together.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct View {
    pub position: [f32; 3],
    f: [f32; 3],
    r: [f32; 3],
    u: [f32; 3],
    tan: f32,
    aspect: f32,
}

impl View {
    pub fn new(c: &Camera3DData, aspect: f32) -> Self {
        fn norm(v: [f32; 3]) -> [f32; 3] {
            let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
            v.map(|x| x / n)
        }
        let p = [c.position.x as f32, c.position.y as f32, c.position.z as f32];
        let f = norm([c.target.x as f32 - p[0], c.target.y as f32 - p[1], c.target.z as f32 - p[2]]);
        let up = [c.up.x as f32, c.up.y as f32, c.up.z as f32];
        let side = [f[1] * up[2] - f[2] * up[1], f[2] * up[0] - f[0] * up[2], f[0] * up[1] - f[1] * up[0]];
        // Looking straight along up: any side will do.
        let r = if side.iter().map(|x| x.abs()).sum::<f32>() < 1e-6 { [1., 0., 0.] } else { norm(side) };
        let u = [r[1] * f[2] - r[2] * f[1], r[2] * f[0] - r[0] * f[2], r[0] * f[1] - r[1] * f[0]];
        Self { position: p, f, r, u, tan: (c.fov_degrees as f32 * std::f32::consts::PI / 360.).tan(), aspect }
    }
    pub fn uniform(&self) -> [f32; 16] {
        let (p, f, r, u) = (self.position, self.f, self.r, self.u);
        [p[0], p[1], p[2], self.tan, f[0], f[1], f[2], self.aspect, r[0], r[1], r[2], 0.1, u[0], u[1], u[2], 10000.]
    }
    /// View then projection by column, as GLSL reads them in the Web player: looking along -z, depth from -1 to 1.
    pub fn matrices(&self) -> [f32; 32] {
        let [.., near, _, _, _, far] = self.uniform();
        let mut m = [0.; 32];
        let back = self.f.map(|x| -x);
        for (row, axis) in [self.r, self.u, back].into_iter().enumerate() {
            for column in 0..3 {
                m[column * 4 + row] = axis[column];
                m[12 + row] -= axis[column] * self.position[column];
            }
        }
        m[15] = 1.;
        (m[16], m[21]) = (1. / (self.tan * self.aspect), 1. / self.tan);
        (m[26], m[27], m[30]) = (-(far + near) / (far - near), -1., -2. * far * near / (far - near));
        m
    }
    /// How far `p` is ahead of the camera.
    pub fn depth(&self, p: [f32; 3]) -> f32 {
        (0..3).map(|n| (p[n] - self.position[n]) * self.f[n]).sum()
    }
    /// Whether any of a ball may be in the picture.
    pub fn intersects(&self, p: [f32; 3], radius: f32) -> bool {
        let d = std::array::from_fn::<_, 3, _>(|n| p[n] - self.position[n]);
        let dot = |v: [f32; 3]| (0..3).map(|n| d[n] * v[n]).sum::<f32>();
        let z = dot(self.f);
        let x = self.tan * self.aspect;
        z + radius >= 0.1
            && z - radius <= 10000.
            && dot(self.r).abs() <= z * x + radius * (1. + x * x).sqrt()
            && dot(self.u).abs() <= z * self.tan + radius * (1. + self.tan * self.tan).sqrt()
    }
    /// The share of the picture's height a ball covers. By its distance, not its depth: turning the camera changes no
    /// copy's detail.
    pub fn cover(&self, p: [f32; 3], radius: f32) -> f32 {
        let distance = (0..3).map(|n| (p[n] - self.position[n]).powi(2)).sum::<f32>().sqrt();
        if distance > radius { radius / (distance * self.tan) } else { f32::INFINITY }
    }
}

/// A ball around everything one copy draws.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Ball {
    pub center: [f32; 3],
    pub radius: f32,
}

impl Ball {
    /// The ball around the box around a mesh's vertices.
    pub fn around(vertices: &[u8], stride: usize) -> Self {
        let mut low = [f32::MAX; 3];
        let mut high = [f32::MIN; 3];
        for vertex in vertices.chunks_exact(stride.max(1)) {
            for axis in 0..3 {
                low[axis] = low[axis].min(float(vertex, axis));
                high[axis] = high[axis].max(float(vertex, axis));
            }
        }
        if low[0] > high[0] {
            return Self { center: [0.; 3], radius: 0. };
        }
        let radius = (0..3).map(|axis| (high[axis] - low[axis]).powi(2)).sum::<f32>().sqrt() * 0.5;
        Self { center: std::array::from_fn(|axis| (low[axis] + high[axis]) * 0.5), radius }
    }

    /// Where the copies of `mesh` stay, in its own coordinates; None when only its material's vertex stage knows
    /// (`stage`) and the game has not said it. `vertices` is the ball around its vertices.
    pub fn of(mesh: &Geometry3D, stage: bool, vertices: impl FnOnce() -> Option<Ball>) -> Option<Ball> {
        match mesh.bounds {
            Some(Geometry3DBounds::Ball { center, radius }) => Some(Ball { center, radius }),
            _ if mesh.material.billboard == Geometry3DBillboard::Screen => None,
            Some(Geometry3DBounds::Vertices) => vertices(),
            None if stage => None,
            None => vertices(),
        }
    }

    /// This ball of one packed copy, in the world.
    pub(crate) fn placed(&self, copy: &[u8]) -> Ball {
        let axes: [[f32; 3]; 3] = std::array::from_fn(|axis| std::array::from_fn(|n| float(copy, axis * 3 + n)));
        let center = std::array::from_fn(|n| (0..3).map(|axis| self.center[axis] * axes[axis][n]).sum::<f32>() + float(copy, 9 + n));
        Ball { center, radius: self.radius * stretch(axes) }
    }
}

pub(crate) fn float(bytes: &[u8], at: usize) -> f32 {
    f32::from_le_bytes(bytes[at * 4..at * 4 + 4].try_into().expect("four bytes"))
}

/// At least the most these axes lengthen anything: their longest when they are square to each other, more for a shear.
fn stretch(axes: [[f32; 3]; 3]) -> f32 {
    let dot = |a: [f32; 3], b: [f32; 3]| (0..3).map(|n| a[n] * b[n]).sum::<f32>().abs();
    axes.map(|a| axes.iter().map(|b| dot(a, *b)).sum::<f32>()).into_iter().fold(0., f32::max).sqrt()
}

/// Transforms as `setInstances` packs its copies: three axes, place, tint and opacity. The rotation is three.js's
/// Euler XYZ.
pub fn packed_copies(transforms: &[Transform3DData], colors: &[[f32; 4]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(transforms.len() * GEOMETRY3D_INSTANCE_BYTES);
    for (i, t) in transforms.iter().enumerate() {
        let ((sx, cx), (sy, cy), (sz, cz)) = (t.rotation.x.sin_cos(), t.rotation.y.sin_cos(), t.rotation.z.sin_cos());
        let axes = [
            ([cy * cz, cx * sz + sx * sy * cz, sx * sz - cx * sy * cz], t.scale.x),
            ([-cy * sz, cx * cz - sx * sy * sz, sx * cz + cx * sy * sz], t.scale.y),
            ([sy, -sx * cy, cx * cy], t.scale.z),
        ];
        let place = [t.position.x, t.position.y, t.position.z];
        let pose = axes.iter().flat_map(|(axis, scale)| axis.map(|v| v * scale)).chain(place).map(|v| v as f32);
        out.extend(pose.chain(colors.get(i).copied().unwrap_or([1.; 4])).flat_map(f32::to_le_bytes));
    }
    out
}

/// The copies of a mesh, packed as `setInstances` does it.
pub fn packed(mesh: &Geometry3D) -> Cow<'_, [u8]> {
    match &mesh.instances {
        Some(packed) => Cow::Borrowed(&packed.bytes),
        None => Cow::Owned(packed_copies(&mesh.transforms, &mesh.colors)),
    }
}

/// The copies one picture draws, by their numbers: those in full detail first, then those of each simpler level.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Shown {
    pub copies: Vec<u16>,
    /// How many of them are in full detail, then in each level.
    pub counts: Vec<u32>,
}

impl Geometry3D {
    /// The levels its copies are drawn in. Copies that blend over each other do it in the order they are given, so they
    /// all stay in full detail.
    pub fn drawn_levels(&self) -> &[Geometry3DLevel] {
        if self.material.blend == Geometry3DBlend::Transparent { &[] } else { &self.levels }
    }
}

/// Which of the packed `copies` of a mesh `view` sees, each at the level its size in the picture allows. None when that
/// is every copy in full detail, as it is for a mesh without a ball.
pub fn shown(copies: &[u8], ball: Ball, view: &View, levels: &[Geometry3DLevel]) -> Option<Shown> {
    let count = copies.len() / GEOMETRY3D_INSTANCE_BYTES;
    let mut by_level = vec![Vec::new(); levels.len() + 1];
    for (at, copy) in copies.chunks_exact(GEOMETRY3D_INSTANCE_BYTES).enumerate() {
        let Ball { center, radius } = ball.placed(copy);
        if view.intersects(center, radius) {
            let cover = view.cover(center, radius);
            by_level[levels.iter().take_while(|level| cover <= level.size).count()].push(at as u16);
        }
    }
    if by_level[0].len() == count {
        return None;
    }
    Some(Shown { counts: by_level.iter().map(|copies| copies.len() as u32).collect(), copies: by_level.concat() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Vec3;

    /// Twenty away from the middle; the picture there is about 23 high.
    fn view() -> View {
        let camera = serde_json::json!({"position":{"x":0,"y":0,"z":20},"target":{"x":0,"y":0,"z":0},"fov_degrees":60});
        View::new(&serde_json::from_value(camera).unwrap(), 1.)
    }
    fn copies(at: &[[f32; 3]], size: f32) -> Vec<u8> {
        let record = |p: &[f32; 3]| [size, 0., 0., 0., size, 0., 0., 0., size, p[0], p[1], p[2], 1., 1., 1., 1.];
        at.iter().flat_map(record).flat_map(f32::to_le_bytes).collect()
    }
    fn row(places: &[f32]) -> Vec<[f32; 3]> {
        places.iter().map(|x| [*x, 0., 0.]).collect()
    }
    fn levels(sizes: &[f32]) -> Vec<Geometry3DLevel> {
        sizes.iter().map(|&size| Geometry3DLevel { index_count: 3, size }).collect()
    }
    const UNIT: Ball = Ball { center: [0.; 3], radius: 1. };

    #[test]
    fn copies_out_of_sight_are_left_out_and_the_others_keep_their_numbers() {
        let row = row(&[-40., -5., 0., 40., 41., 5.]);
        let seen = |copies: &[u8], ball| shown(copies, ball, &view(), &[]);
        assert_eq!(seen(&copies(&row, 1.), UNIT), Some(Shown { copies: vec![1, 2, 5], counts: vec![3] }));
        assert_eq!(seen(&copies(&row, 40.), UNIT), None, "a large copy reaches in from outside, and nothing is left out");
        let behind = [[0., 0., 30.]];
        assert_eq!(seen(&copies(&behind, 1.), UNIT), Some(Shown { copies: vec![], counts: vec![0] }));
        assert_eq!(seen(&copies(&behind, 1.), Ball { center: [0., 0., -30.], radius: 1. }), None, "where the mesh is");
        assert_eq!(seen(&[], UNIT), None);
    }

    #[test]
    fn a_copy_gets_simpler_as_it_covers_less_of_the_picture_and_no_turn_of_the_camera_changes_that() {
        // Of radius 1: 2 / 23.1 of the height at 20 away, half of that at 40, twice at 10.
        let places = copies(&[[0., 0., 0.], [0., 0., -20.], [0., 0., 10.], [0., 0., 19.5]], 1.);
        let found = shown(&places, UNIT, &view(), &levels(&[0.1, 0.05])).unwrap();
        assert_eq!(found, Shown { copies: vec![2, 3, 0, 1], counts: vec![2, 1, 1] });
        assert_eq!(shown(&places, UNIT, &view(), &levels(&[0.01])), None, "none is that small");
        // A copy three times as large is as detailed as one three times as near.
        assert_eq!(shown(&copies(&[[0.; 3]], 3.), UNIT, &view(), &levels(&[0.1])), None);
        let turned = |x: f64| {
            let camera = serde_json::json!({"position":{"x":0,"y":0,"z":20},"target":{"x":x,"y":0,"z":0},"fov_degrees":60});
            View::new(&serde_json::from_value(camera).unwrap(), 1.).cover([0.; 3], 1.)
        };
        assert!((turned(0.) - 0.0866).abs() < 1e-4 && turned(0.) == turned(8.));
        assert_eq!(view().cover([0., 0., 20.], 1.), f32::INFINITY, "a camera inside a copy sees all of it");
    }

    #[test]
    fn a_shear_never_makes_the_ball_too_small() {
        assert!((stretch([[2., 0., 0.], [0., 3., 0.], [0., 0., 1.]]) - 3.).abs() < 1e-6);
        // x and y axes nearly the same way: (1, 1, 0) / sqrt 2 lands almost twice as far.
        let axes = [[1., 0., 0.], [1., 0.1, 0.], [0., 0., 1.]];
        assert!(stretch(axes) >= (2f32.powi(2) + 0.01).sqrt() / 2f32.sqrt());
    }

    #[test]
    fn a_transform_packs_to_its_axes_place_and_tint() {
        let v = |[x, y, z]: [f64; 3]| Vec3 { x, y, z };
        let at = |rotation| Transform3DData { position: v([1., 2., 3.]), rotation: v(rotation), scale: v([2., 3., 4.]) };
        let packed = |transforms: &[_], colors: &[_]| -> Vec<f32> {
            packed_copies(transforms, colors).chunks_exact(4).map(|n| f32::from_le_bytes(n.try_into().unwrap())).collect()
        };
        let quarter = std::f64::consts::FRAC_PI_2;
        let turned = packed(&[at([0., 0., quarter]), at([0.; 3])], &[[0.5, 1., 1., 0.25]]);
        let near = |a: &[f32], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6);
        assert!(near(&turned[0..3], [0., 2., 0.]) && near(&turned[3..6], [-3., 0., 0.]) && near(&turned[6..9], [0., 0., 4.]));
        assert_eq!(turned[9..16], [1., 2., 3., 0.5, 1., 1., 0.25]);
        assert_eq!(turned[28..32], [1.; 4], "a copy without a tint is white and opaque");
        assert!(near(&packed(&[at([0., quarter, 0.])], &[])[0..3], [0., 0., -2.]));
    }

    #[test]
    fn the_ball_around_vertices_is_the_one_around_their_box() {
        let vertices: Vec<u8> = [0f32, 2.].iter().flat_map(|z| [5., 6., *z, 0., 0., 0., 0., 0., 0.]).flat_map(f32::to_le_bytes).collect();
        assert_eq!(Ball::around(&vertices, 36), Ball { center: [5., 6., 1.], radius: 1. });
        assert_eq!(Ball::around(&[], 36), Ball { center: [0.; 3], radius: 0. });
    }

    #[test]
    fn frustum_rejects_offscreen_and_behind_camera() {
        let camera = serde_json::json!({"position":{"x":0,"y":0,"z":10},"target":{"x":0,"y":0,"z":0},"fov_degrees":60});
        let v = View::new(&serde_json::from_value(camera).unwrap(), 16. / 9.);
        assert!(v.intersects([0.; 3], 1.));
        assert!(!v.intersects([1000., 0., 0.], 1.));
        assert!(!v.intersects([0., 0., 30.], 1.));
    }

    #[test]
    fn the_matrices_place_a_point_where_render_wgsl_does() {
        let camera = serde_json::json!({"position":{"x":3,"y":8,"z":10},"target":{"x":1,"y":0,"z":-2},"fov_degrees":40});
        let v = View::new(&serde_json::from_value(camera).unwrap(), 0.5);
        let m = v.matrices();
        let times =
            |m: &[f32], p: [f32; 4]| -> [f32; 4] { std::array::from_fn(|row| (0..4).map(|column| m[column * 4 + row] * p[column]).sum()) };
        for p in [[1., 0., -2.], [4., 1., -30.], [-2., 3., 5.]] {
            let clip = times(&m[16..], times(&m[..16], [p[0], p[1], p[2], 1.]));
            let d: [f32; 3] = std::array::from_fn(|n| p[n] - v.position[n]);
            let dot = |a: [f32; 3]| (0..3).map(|n| d[n] * a[n]).sum::<f32>();
            let depth = dot(v.f);
            // The vertex stage of render.wgsl, whose depth runs from 0 to 1 (unone_place turns the one into the other).
            let world = [dot(v.r) / (v.tan * v.aspect), dot(v.u) / v.tan, (10000. * depth - 1000.) / 9999.9, depth];
            let placed = [clip[0], clip[1], (clip[2] + clip[3]) * 0.5, clip[3]];
            assert!(placed.iter().zip(world).all(|(a, b)| (a - b).abs() < 2e-5 * depth), "{placed:?} {world:?}");
            assert!((v.depth(p) - depth).abs() < 1e-5);
        }
    }

    #[test]
    fn vertical_camera_has_nonzero_basis() {
        let camera = serde_json::json!({"position":{"x":0,"y":10,"z":0},"target":{"x":0,"y":0,"z":0},"fov_degrees":60});
        let v = View::new(&serde_json::from_value(camera).unwrap(), 1.);
        assert!(v.intersects([0.; 3], 1.));
        assert!(!v.intersects([1000., 0., 0.], 1.));
    }
}
