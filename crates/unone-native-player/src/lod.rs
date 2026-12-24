//! Presentation-only selection; shared asset validation lives in Core.
pub fn validate(p: &[f32], uv: &[f32], i: &[u32]) -> Result<(), String> {
    unone_engine::validate_mesh_geometry(p, uv, i).map_err(|e| e.to_string())
}
pub fn levels(value: &serde_json::Value) -> Result<Vec<unone_engine::MeshLod>, String> {
    let mesh: unone_engine::MeshAsset =
        serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
    mesh.validate().map_err(|e| e.to_string())?;
    Ok(mesh.lods)
}
pub fn select(position: [f32; 3], camera: [f32; 3], distances: &[f32]) -> usize {
    let d = position
        .iter()
        .zip(camera)
        .map(|(p, c)| (p - c) * (p - c))
        .sum::<f32>();
    distances.iter().take_while(|v| d >= **v * **v).count()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distance_boundaries() {
        assert_eq!(select([0.; 3], [9., 0., 0.], &[10., 20.]), 0);
        assert_eq!(select([0.; 3], [10., 0., 0.], &[10., 20.]), 1);
        assert_eq!(select([0.; 3], [20., 0., 0.], &[10., 20.]), 2);
    }
    #[test]
    fn malformed_geometry_fails() {
        assert!(validate(&[0.; 9], &[0.; 6], &[0, 1, 4]).is_err());
        assert!(validate(&[f32::NAN; 9], &[0.; 6], &[0, 1, 2]).is_err());
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct View {
    pub position: [f32; 3],
    f: [f32; 3],
    r: [f32; 3],
    u: [f32; 3],
    tan: f32,
    aspect: f32,
}
impl View {
    pub fn new(c: &unone_engine::Camera3DData, aspect: f32) -> Self {
        fn norm(v: [f32; 3]) -> [f32; 3] {
            let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
            v.map(|x| x / n)
        }
        let p = [
            c.position.x as f32,
            c.position.y as f32,
            c.position.z as f32,
        ];
        let f = norm([
            c.target.x as f32 - p[0],
            c.target.y as f32 - p[1],
            c.target.z as f32 - p[2],
        ]);
        let up = [c.up.x as f32, c.up.y as f32, c.up.z as f32];
        let side = [
            f[1] * up[2] - f[2] * up[1],
            f[2] * up[0] - f[0] * up[2],
            f[0] * up[1] - f[1] * up[0],
        ];
        // Looking straight along up: any side will do.
        let r = if side.iter().map(|x| x.abs()).sum::<f32>() < 1e-6 {
            [1., 0., 0.]
        } else {
            norm(side)
        };
        let u = [
            r[1] * f[2] - r[2] * f[1],
            r[2] * f[0] - r[0] * f[2],
            r[0] * f[1] - r[1] * f[0],
        ];
        Self {
            position: p,
            f,
            r,
            u,
            tan: (c.fov_degrees as f32 * std::f32::consts::PI / 360.).tan(),
            aspect,
        }
    }
    pub fn uniform(&self) -> [f32; 16] {
        [
            self.position[0],
            self.position[1],
            self.position[2],
            self.tan,
            self.f[0],
            self.f[1],
            self.f[2],
            self.aspect,
            self.r[0],
            self.r[1],
            self.r[2],
            0.1,
            self.u[0],
            self.u[1],
            self.u[2],
            10000.,
        ]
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
}

#[cfg(test)]
mod view_tests {
    use super::*;
    #[test]
    fn frustum_rejects_offscreen_and_behind_camera() {
        let c=serde_json::from_value(serde_json::json!({"position":{"x":0,"y":0,"z":10},"target":{"x":0,"y":0,"z":0},"fov_degrees":60})).unwrap();
        let v = View::new(&c, 16. / 9.);
        assert!(v.intersects([0.; 3], 1.));
        assert!(!v.intersects([1000., 0., 0.], 1.));
        assert!(!v.intersects([0., 0., 30.], 1.));
    }
    #[test]
    fn the_matrices_place_a_point_where_render_wgsl_does() {
        let camera = serde_json::json!({"position":{"x":3,"y":8,"z":10},"target":{"x":1,"y":0,"z":-2},"fov_degrees":40});
        let c = serde_json::from_value(camera).unwrap();
        let v = View::new(&c, 0.5);
        let m = v.matrices();
        let times = |m: &[f32], p: [f32; 4]| -> [f32; 4] {
            std::array::from_fn(|row| (0..4).map(|column| m[column * 4 + row] * p[column]).sum())
        };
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
        let c=serde_json::from_value(serde_json::json!({"position":{"x":0,"y":10,"z":0},"target":{"x":0,"y":0,"z":0},"fov_degrees":60})).unwrap();
        let v = View::new(&c, 1.);
        assert!(v.intersects([0.; 3], 1.));
        assert!(!v.intersects([1000., 0., 0.], 1.));
    }
}
