//! Presentation bytes beside the canonical JSON: instance batches, mesh
//! vertices/indices and data-texture texels travel as Wasm memory views or
//! base64 in the presented world, never in the canonical one.
use super::sight_transport::{Meshes, Prepared};
use super::table_transport::Change;
use super::*;
use std::collections::BTreeMap;
// Instance batches publish their presentation transport in place of the
// canonical {asset,count,format} entries: a Wasm memory view or base64 bytes,
// encoded directly instead of re-parsing and re-encoding the whole world.
pub(super) struct InstanceTransport<'a>(pub(super) &'a WorldSnapshot);
impl Serialize for InstanceTransport<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        #[derive(Serialize)]
        struct View {
            offset: usize,
            byte_length: usize,
            revision: String,
        }
        #[derive(Serialize)]
        struct Entry<'a> {
            asset: &'a str,
            count: usize,
            format: &'static str,
            #[serde(skip_serializing_if = "Option::is_none")]
            memory: Option<View>,
            #[serde(skip_serializing_if = "Option::is_none")]
            data: Option<&'a str>,
        }
        let memory = INSTANCE_MEMORY.with(|m| m.get());
        let mut map = serializer.serialize_map(Some(self.0.instances3d.len()))?;
        for (id, batch) in &self.0.instances3d {
            map.serialize_entry(
                id,
                &Entry {
                    asset: &batch.asset,
                    count: batch.count,
                    format: batch.format,
                    memory: memory.then(|| View {
                        offset: batch.packed.as_ptr() as usize,
                        byte_length: batch.packed.len(),
                        revision: batch.revision.to_string(),
                    }),
                    data: (!memory).then(|| batch.data()),
                },
            )?;
        }
        map.end()
    }
}
// Canonical meshes carry no bytes. The wire adds them to each entry: memory
// views of the immutable bytes, or base64 encoded once per mesh generation.
// With a change named, this table and the two below hold only what changed.
pub(super) struct Geometry3DTransport<'a>(pub(super) &'a Meshes<'a>, pub(super) Option<&'a Change<'a>>);
impl Serialize for Geometry3DTransport<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        #[derive(Serialize)]
        struct View {
            offset: usize,
            byte_length: usize,
        }
        #[derive(Serialize)]
        struct Views {
            vertices: View,
            indices: View,
        }
        #[derive(Serialize)]
        struct Entry<'a> {
            format: &'static str,
            #[serde(skip_serializing_if = "Option::is_none")]
            texture: Option<&'a str>,
            material: &'a unone_engine::Geometry3DMaterial,
            vertex_count: usize,
            index_count: usize,
            #[serde(skip_serializing_if = "<[_]>::is_empty")]
            levels: &'a [unone_engine::Geometry3DLevel],
            revision: u64,
            #[serde(skip_serializing_if = "Option::is_none")]
            memory: Option<Views>,
            #[serde(skip_serializing_if = "Option::is_none")]
            vertices: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            indices: Option<&'a str>,
        }
        let view = |bytes: &[u8]| View { offset: bytes.as_ptr() as usize, byte_length: bytes.len() };
        let memory = INSTANCE_MEMORY.with(|m| m.get());
        let rows = super::table_transport::rows(&self.0.geometry3d, self.1);
        let mut map = serializer.serialize_map(Some(rows.len()))?;
        for (id, mesh) in rows {
            let encoded = (!memory).then(|| mesh.encoded());
            map.serialize_entry(
                id,
                &Entry {
                    format: mesh.format(),
                    texture: mesh.texture.as_deref(),
                    material: &mesh.material,
                    vertex_count: mesh.vertex_count(),
                    index_count: mesh.index_count(),
                    levels: &mesh.levels,
                    revision: mesh.revision,
                    memory: memory.then(|| Views { vertices: view(&mesh.vertices), indices: view(&mesh.indices) }),
                    vertices: encoded.map(|[vertices, _]| vertices.as_str()),
                    indices: encoded.map(|[_, indices]| indices.as_str()),
                },
            )?;
        }
        map.end()
    }
}
// Canonical data textures carry shape and revision; the wire adds their
// texels as a memory view or base64 encoded once per revision, like meshes.
/// The materials without their uniform values, or those values alone (`shader_uniforms`).
pub(super) struct MaterialTransport<'a>(pub(super) &'a WorldSnapshot, pub(super) &'a Change<'a>);
pub(super) struct UniformTransport<'a>(pub(super) &'a WorldSnapshot, pub(super) &'a Change<'a>);
impl Serialize for MaterialTransport<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // The canonical encoding of a material, less one field.
        #[derive(Serialize)]
        struct Entry<'a> {
            fragment: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            vertex: Option<&'a str>,
            #[serde(skip_serializing_if = "<[_]>::is_empty")]
            attributes: &'a [unone_engine::ShaderAttribute],
            #[serde(skip_serializing_if = "<[_]>::is_empty")]
            varyings: &'a [unone_engine::ShaderVarying],
            #[serde(skip_serializing_if = "BTreeMap::is_empty")]
            samplers: &'a BTreeMap<String, unone_engine::ShaderSampler>,
            #[serde(skip_serializing_if = "Option::is_none")]
            blend: Option<unone_engine::Geometry3DBlend>,
            #[serde(skip_serializing_if = "Option::is_none")]
            double_sided: Option<bool>,
            #[serde(skip_serializing_if = "<[_]>::is_empty")]
            also_drawn: &'a [unone_engine::ShaderLook],
            #[serde(skip_serializing_if = "std::ops::Not::not")]
            on_sprites: bool,
            #[serde(skip_serializing_if = "std::ops::Not::not")]
            prepare_first: bool,
        }
        let rows = super::table_transport::rows(&self.0.shader_materials, Some(self.1));
        serializer.collect_map(rows.map(|(id, material)| {
            // A field that is added here has to be written here.
            let unone_engine::ShaderMaterialDefinition {
                fragment,
                vertex,
                uniforms: _,
                attributes,
                varyings,
                samplers,
                blend,
                double_sided,
                also_drawn,
                on_sprites,
                prepare_first,
            } = material;
            let entry = Entry {
                fragment,
                vertex: vertex.as_deref(),
                attributes,
                varyings,
                samplers,
                blend: *blend,
                double_sided: *double_sided,
                also_drawn,
                on_sprites: *on_sprites,
                prepare_first: *prepare_first,
            };
            (id, entry)
        }))
    }
}
impl Serialize for UniformTransport<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let rows = super::table_transport::rows(&self.0.shader_materials, Some(self.1));
        serializer.collect_map(rows.map(|(id, material)| (id, &material.uniforms)))
    }
}
pub(super) struct DataTextureTransport<'a>(pub(super) &'a WorldSnapshot, pub(super) Option<&'a Change<'a>>);
impl Serialize for DataTextureTransport<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        #[derive(Serialize)]
        struct View {
            offset: usize,
            byte_length: usize,
        }
        #[derive(Serialize)]
        struct Entry<'a> {
            width: u32,
            height: u32,
            format: unone_engine::DataTextureFormat,
            revision: u64,
            #[serde(skip_serializing_if = "Option::is_none")]
            memory: Option<View>,
            #[serde(skip_serializing_if = "Option::is_none")]
            data: Option<&'a str>,
        }
        let memory = INSTANCE_MEMORY.with(|m| m.get());
        let rows = super::table_transport::rows(&self.0.data_textures, self.1);
        let mut map = serializer.serialize_map(Some(rows.len()))?;
        for (id, texture) in rows {
            map.serialize_entry(
                id,
                &Entry {
                    width: texture.width,
                    height: texture.height,
                    format: texture.format,
                    revision: texture.revision,
                    memory: memory.then(|| View { offset: texture.bytes.as_ptr() as usize, byte_length: texture.bytes.len() }),
                    data: (!memory).then(|| texture.encoded()),
                },
            )?;
        }
        map.end()
    }
}
// Packed mesh copies (`geometry3d.setInstances`) carry count and revision
// canonically; the wire adds their bytes as a memory view or base64 encoded
// once per revision, like data textures.
pub(super) struct Geometry3DInstanceTransport<'a>(pub(super) &'a Meshes<'a>, pub(super) Option<&'a Change<'a>>);
impl Serialize for Geometry3DInstanceTransport<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        #[derive(Serialize)]
        struct View {
            offset: usize,
            byte_length: usize,
        }
        #[derive(Serialize)]
        struct Entry<'a> {
            format: &'static str,
            count: usize,
            revision: u64,
            #[serde(skip_serializing_if = "Option::is_none")]
            memory: Option<View>,
            #[serde(skip_serializing_if = "Option::is_none")]
            data: Option<&'a str>,
        }
        let memory = INSTANCE_MEMORY.with(|m| m.get());
        let rows = super::table_transport::rows(&self.0.instances, self.1);
        let mut map = serializer.serialize_map(Some(rows.len()))?;
        for (id, instances) in rows {
            map.serialize_entry(
                id,
                &Entry {
                    format: unone_engine::GEOMETRY3D_INSTANCE_FORMAT,
                    count: instances.count,
                    revision: instances.revision,
                    memory: memory.then(|| View { offset: instances.bytes.as_ptr() as usize, byte_length: instances.bytes.len() }),
                    data: (!memory).then(|| instances.data()),
                },
            )?;
        }
        map.end()
    }
}
// Timed effects: the compiled table and the pieces' rows, as views or base64
// with the revision each changes with, and this frame's clocks. Only the
// presented world carries them; observations hold counts and a hash.
pub(super) struct FxTransport<'a>(pub(super) &'a unone_engine::fx::FxDraw);
impl Serialize for FxTransport<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct View {
            offset: usize,
            byte_length: usize,
        }
        #[derive(Serialize)]
        struct Entry<'a> {
            revision: u64,
            #[serde(skip_serializing_if = "Option::is_none")]
            memory: Option<View>,
            #[serde(skip_serializing_if = "Option::is_none")]
            data: Option<&'a str>,
        }
        #[derive(Serialize)]
        struct Wire<'a> {
            format: &'static str,
            z_up: bool,
            clocks: &'a [f64],
            texels: Entry<'a>,
            rows: Entry<'a>,
            records: Entry<'a>,
            members: Entry<'a>,
        }
        let memory = INSTANCE_MEMORY.with(|m| m.get());
        let bytes = &self.0.bytes;
        let encoded = (!memory).then(|| bytes.encoded());
        let entry = |revision: u64, view: &[u8], index: usize| Entry {
            revision,
            memory: memory.then_some(View { offset: view.as_ptr() as usize, byte_length: view.len() }),
            data: encoded.map(|encoded| encoded[index].as_str()),
        };
        Wire {
            format: "fx-rows-v1",
            z_up: self.0.z_up,
            clocks: &self.0.clocks,
            texels: entry(bytes.program_revision, &bytes.texels, 0),
            rows: entry(bytes.revision, &bytes.rows, 1),
            records: entry(bytes.revision, &bytes.records, 2),
            members: entry(bytes.revision, &bytes.members, 3),
        }
        .serialize(serializer)
    }
}
// Where meshes draw, when the tables travel by difference or are not the world's own.
pub(super) struct Geometry3DPlacementTransport<'a>(pub(super) &'a Meshes<'a>, pub(super) Option<&'a Change<'a>>);
impl Serialize for Geometry3DPlacementTransport<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(super::table_transport::rows(&self.0.placements, self.1))
    }
}
/// Packed instance, mesh and texel bytes the published memory views point
/// into; kept alive until the next complete publication.
pub(super) fn instance_leases(snapshot: &WorldSnapshot, sight: &Prepared<'_>) -> Vec<std::sync::Arc<[u8]>> {
    if !INSTANCE_MEMORY.with(|m| m.get()) {
        return Vec::new();
    }
    snapshot
        .instances3d
        .values()
        .map(|batch| batch.packed.clone())
        .chain(sight.meshes.geometry3d.values().flat_map(|mesh| [mesh.vertices.clone(), mesh.indices.clone()]))
        .chain(sight.meshes.instances.values().map(|instances| instances.bytes.clone()))
        .chain(snapshot.data_textures.values().map(|texture| texture.bytes.clone()))
        .chain(snapshot.fx_draw.iter().flat_map(|draw| {
            let bytes = &draw.bytes;
            [bytes.texels.clone(), bytes.rows.clone(), bytes.records.clone(), bytes.members.clone()]
        }))
        .chain(sight.leases())
        .collect()
}
/// Whether the world has presentation bytes that travel beside the canonical JSON.
pub(super) fn has_byte_transport(snapshot: &WorldSnapshot) -> bool {
    !(snapshot.instances3d.is_empty() && snapshot.geometry3d.is_empty() && snapshot.data_textures.is_empty() && snapshot.fx_draw.is_none())
}
