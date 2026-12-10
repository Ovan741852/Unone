//! The world's meshes: the package's mesh assets and their levels of detail,
//! the built-in primitives and heightfield terrain.
use std::{collections::{BTreeMap, HashMap}, sync::Arc};

use wgpu::util::DeviceExt;

use crate::Package;
use super::{Gpu, R, Stats, textures::Textures};

/// Uploaded geometry and the texture it draws with.
pub(super) struct Mesh {
    pub(super) vertices: wgpu::Buffer,
    pub(super) indices: wgpu::Buffer,
    /// Index count.
    pub(super) count: u32,
    /// Distance of the farthest vertex from the mesh origin.
    pub(super) radius: f32,
    pub(super) texture: Arc<wgpu::BindGroup>,
}

impl Mesh {
    /// Upload interleaved vertices (lighting::mesh_vertices) and their
    /// indices; `labels` name the vertex and index buffers.
    fn upload(device: &wgpu::Device, labels: [Option<&str>; 2], vertices: &[f32], indices: &[u32], radius: f32, texture: Arc<wgpu::BindGroup>) -> Self {
        Self {
            vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: labels[0],
                contents: bytemuck::cast_slice(vertices),
                usage: wgpu::BufferUsages::VERTEX,
            }),
            indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: labels[1],
                contents: bytemuck::cast_slice(indices),
                usage: wgpu::BufferUsages::INDEX,
            }),
            count: indices.len() as u32,
            radius,
            texture,
        }
    }
}

/// Meshes by id. Levels of detail are "@lod:i:base" and heightfields
/// "@heightfield:id".
#[derive(Default)]
pub(super) struct Meshes {
    by_id: BTreeMap<String, Mesh>,
    /// Lower levels of detail by mesh id: (distance, level's mesh id), nearest first.
    lods: BTreeMap<String, Vec<(f32, String)>>,
    /// The revision each heightfield's mesh was built from.
    heightfield_revisions: BTreeMap<String, u64>,
}

impl Meshes {
    /// The package's mesh assets. Their atlases go into `textures`, uploaded
    /// once however many meshes share one.
    pub(super) fn load(gpu: &Gpu, assets: &[serde_json::Value], index: &HashMap<&str, &serde_json::Value>, package: &Package, textures: &mut Textures) -> R<Self> {
        let mut meshes = Self::default();
        for asset in assets {
            let kind = asset["kind"].as_str().unwrap_or("");
            if matches!(kind, "audio" | "spine" | "effekseer" | "data") {
                // These assets are host adapters, not GPU mesh inputs. Keep
                // them in the verified package so the player can report a
                // precise presentation warning instead of rejecting the
                // entire scene before its supported visuals are drawn.
                continue;
            }
            if !["mesh3d", "texture2d"].contains(&kind) {
                return Err(format!("NATIVE_DECODER_UNAVAILABLE: {kind}"));
            }
            if kind == "mesh3d" {
                meshes.load_mesh(gpu, asset, index, package, textures)?;
            }
        }
        Ok(meshes)
    }

    fn load_mesh(&mut self, gpu: &Gpu, asset: &serde_json::Value, index: &HashMap<&str, &serde_json::Value>, package: &Package, textures: &mut Textures) -> R<()> {
        let value: serde_json::Value = serde_json::from_slice(package.get(&format!(
            "content/{}",
            asset["source"].as_str().ok_or("ASSET_SOURCE_MISSING")?
        ))?)
        .map_err(|e| e.to_string())?;
        let positions: Vec<f32> =
            serde_json::from_value(value["positions"].clone()).map_err(|e| e.to_string())?;
        let uvs: Vec<f32> =
            serde_json::from_value(value["uvs"].clone()).map_err(|e| e.to_string())?;
        let indices: Vec<u32> =
            serde_json::from_value(value["indices"].clone()).map_err(|e| e.to_string())?;
        crate::lod::validate(&positions, &uvs, &indices)?;
        let lower = crate::lod::levels(&value)?;
        if positions.len() % 3 != 0
            || uvs.len() != positions.len() / 3 * 2
            || indices.iter().any(|i| *i as usize >= positions.len() / 3)
        {
            return Err("MESH_INVALID".into());
        }
        let normals = crate::lighting::vertex_normals(&positions, &indices);
        let vertices = crate::lighting::mesh_vertices(&positions, |i| [uvs[i * 2], 1. - uvs[i * 2 + 1]], &normals);
        let texture_id = value["texture"].as_str().ok_or("TEXTURE_ID_MISSING")?;
        let texture = textures.mesh_atlas(gpu, index, texture_id, package)?;
        let id = asset["id"].as_str().ok_or("ASSET_ID_MISSING")?;
        self.by_id.insert(id.into(), Mesh::upload(&gpu.device, [None, None], &vertices, &indices, bounding_radius(&positions), texture));
        self.add_lods(&gpu.device, id, &lower);
        Ok(())
    }

    /// Upload `base`'s lower levels as "@lod:i:base", drawn with its texture
    /// and culled by its radius.
    fn add_lods(&mut self, device: &wgpu::Device, base: &str, lower: &[unone_engine::MeshLod]) {
        let mut chain = Vec::new();
        for (i, l) in lower.iter().enumerate() {
            let id = format!("@lod:{i}:{base}");
            let texture = self.by_id[base].texture.clone();
            let normals = crate::lighting::vertex_normals(&l.positions, &l.indices);
            let vertices = crate::lighting::mesh_vertices(&l.positions, |n| [l.uvs[n * 2], 1. - l.uvs[n * 2 + 1]], &normals);
            let mesh = Mesh::upload(device, [Some("lod-vertices"), Some("lod-indices")], &vertices, &l.indices, self.by_id[base].radius, texture);
            self.by_id.insert(id.clone(), mesh);
            chain.push((l.distance, id));
        }
        if !chain.is_empty() {
            self.lods.insert(base.to_owned(), chain);
        }
    }

    /// Built-in meshes are part of the host contract, not project assets.  Keep
    /// them available even when `content/assets.json` is intentionally empty (for
    /// example the jobs sample uses `mesh://primitive/box`).
    pub(super) fn add_builtins(&mut self, device: &wgpu::Device, texture: Arc<wgpu::BindGroup>) {
        self.by_id.insert("mesh://primitive/box".to_string(), builtin_box(device, texture.clone()));
        self.by_id.insert("mesh://primitive/sphere".to_string(), builtin_sphere(device, texture));
    }

    pub(super) fn contains(&self, id: &str) -> bool {
        self.by_id.contains_key(id)
    }

    pub(super) fn get(&self, id: &str) -> Option<&Mesh> {
        self.by_id.get(id)
    }

    /// The mesh `id`, which the caller knows exists.
    pub(super) fn mesh(&self, id: &str) -> &Mesh {
        &self.by_id[id]
    }

    /// Mesh `id`'s lower levels of detail: (distance, level's mesh id).
    pub(super) fn lods(&self, id: &str) -> Option<&Vec<(f32, String)>> {
        self.lods.get(id)
    }

    /// Drop the meshes of heightfields the scene no longer has.
    pub(super) fn forget_removed_heightfields(&mut self, s: &unone_engine::WorldSnapshot) {
        let removed: Vec<_> = self.heightfield_revisions.keys()
            .filter(|id| !s.heightfields.contains_key(*id)).cloned().collect();
        for id in removed {
            self.heightfield_revisions.remove(&id);
            self.by_id.remove(&format!("@heightfield:{id}"));
        }
    }

    /// Rebuild heightfield `id`'s mesh if its revision changed. Returns the
    /// mesh's id.
    pub(super) fn sync_heightfield(&mut self, device: &wgpu::Device, id: &str, field: &unone_engine::Heightfield, textures: &Textures, stats: &mut Stats) -> R<String> {
        let asset = format!("@heightfield:{id}");
        let definition = field.definition();
        if self.heightfield_revisions.get(id) != Some(&field.revision()) {
            let texture = textures.bind_group(&definition.texture).cloned()
                .ok_or_else(|| format!("NATIVE_HEIGHTFIELD_TEXTURE_MISSING: {}", definition.texture))?;
            let mesh = field.mesh();
            let normals = crate::lighting::vertex_normals(&mesh.positions, &mesh.indices);
            // Heightfield UVs use image-row coordinates: v=0 is PNG top.
            let vertices = crate::lighting::mesh_vertices(&mesh.positions, |n| [mesh.uvs[n * 2], mesh.uvs[n * 2 + 1]], &normals);
            stats.uploaded += (vertices.len() * 4 + mesh.indices.len() * 4) as u64;
            let labels = [Some("heightfield-vertices"), Some("heightfield-indices")];
            self.by_id.insert(asset.clone(), Mesh::upload(device, labels, &vertices, &mesh.indices, bounding_radius(&mesh.positions), texture));
            self.heightfield_revisions.insert(id.to_owned(), field.revision());
        }
        Ok(asset)
    }
}

/// Distance of the farthest vertex from the origin.
fn bounding_radius(positions: &[f32]) -> f32 {
    positions.chunks_exact(3).map(|p| p.iter().map(|x| x * x).sum::<f32>().sqrt()).fold(0., f32::max)
}

fn builtin_box(
    device: &wgpu::Device,
    texture: Arc<wgpu::BindGroup>,
) -> Mesh {
    // 24 vertices keep a separate UV seam for every cube face.
    let faces: [[[f32; 3]; 4]; 6] = [
        [[-0.5, -0.5, -0.5], [0.5, -0.5, -0.5], [0.5, 0.5, -0.5], [-0.5, 0.5, -0.5]],
        [[0.5, -0.5, 0.5], [-0.5, -0.5, 0.5], [-0.5, 0.5, 0.5], [0.5, 0.5, 0.5]],
        [[-0.5, -0.5, 0.5], [-0.5, -0.5, -0.5], [-0.5, 0.5, -0.5], [-0.5, 0.5, 0.5]],
        [[0.5, -0.5, -0.5], [0.5, -0.5, 0.5], [0.5, 0.5, 0.5], [0.5, 0.5, -0.5]],
        [[-0.5, 0.5, -0.5], [0.5, 0.5, -0.5], [0.5, 0.5, 0.5], [-0.5, 0.5, 0.5]],
        [[-0.5, -0.5, 0.5], [0.5, -0.5, 0.5], [0.5, -0.5, -0.5], [-0.5, -0.5, -0.5]],
    ];
    let uv = [[0., 1.], [1., 1.], [1., 0.], [0., 0.]];
    let normals: [[f32; 3]; 6] = [[0., 0., -1.], [0., 0., 1.], [-1., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., -1., 0.]];
    let mut vertices = Vec::with_capacity(24 * 8);
    let mut indices = Vec::with_capacity(36);
    for (face, corners) in faces.into_iter().enumerate() {
        let base = (face * 4) as u32;
        for (corner, position) in corners.into_iter().enumerate() {
            vertices.extend_from_slice(&position);
            vertices.extend_from_slice(&uv[corner]);
            vertices.extend_from_slice(&normals[face]);
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    let labels = [Some("native-primitive-box-vertices"), Some("native-primitive-box-indices")];
    Mesh::upload(device, labels, &vertices, &indices, 3f32.sqrt() * 0.5, texture)
}

fn builtin_sphere(
    device: &wgpu::Device,
    texture: Arc<wgpu::BindGroup>,
) -> Mesh {
    const RINGS: u32 = 12;
    const SEGMENTS: u32 = 24;
    let mut vertices = Vec::with_capacity(((RINGS + 1) * (SEGMENTS + 1) * 8) as usize);
    for ring in 0..=RINGS {
        let v = ring as f32 / RINGS as f32;
        let phi = v * std::f32::consts::PI;
        for segment in 0..=SEGMENTS {
            let u = segment as f32 / SEGMENTS as f32;
            let theta = u * std::f32::consts::TAU;
            let sin_phi = phi.sin();
            vertices.extend_from_slice(&[
                sin_phi * theta.cos() * 0.5,
                phi.cos() * 0.5,
                sin_phi * theta.sin() * 0.5,
                u,
                1. - v,
                sin_phi * theta.cos(),
                phi.cos(),
                sin_phi * theta.sin(),
            ]);
        }
    }
    let mut indices = Vec::with_capacity((RINGS * SEGMENTS * 6) as usize);
    for ring in 0..RINGS {
        for segment in 0..SEGMENTS {
            let row = SEGMENTS + 1;
            let a = ring * row + segment;
            let b = a + row;
            indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    let labels = [Some("native-primitive-sphere-vertices"), Some("native-primitive-sphere-indices")];
    Mesh::upload(device, labels, &vertices, &indices, 0.5, texture)
}
