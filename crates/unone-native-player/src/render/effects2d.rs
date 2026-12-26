//! Timed effects (`api.fx`), seen by the 2D camera or the 3D one: the engine's tables go to the GPU as they are, and the
//! Web player's own vertex stage places every piece from its age (web/renderer/fx.js).
use std::sync::Arc;

use unone_engine::{
    WorldSnapshot,
    fx::{FX_LAYOUT, FxDraw, FxPart, MAX_FX_CLOCKS, SLOTS},
};
use unone_shader::{Draw, FX_SHARED_BYTES, FX_TABLE_WIDTH, FxDefines};

use super::{
    Gpu, R, Stats,
    programs::{Blend, Look, Programs, Retained, Shape, Wanted, cutoff},
    scene2d::{Frame, Item, Kind, Order},
    textures::Sampling,
};

const ROW_BYTES: usize = FX_TABLE_WIDTH as usize * 16;

/// A float texture that holds one of the engine's byte tables.
#[derive(Default)]
struct Table {
    texture: Option<wgpu::Texture>,
    revision: Option<u64>,
}

impl Table {
    /// Whether the texture itself is new, so that its bind group must be made again.
    fn write(&mut self, gpu: &Gpu, revision: u64, bytes: &[u8], stats: &mut Stats) -> bool {
        if self.revision == Some(revision) {
            return false;
        }
        self.revision = Some(revision);
        let rows = bytes.len().div_ceil(ROW_BYTES).max(1) as u32;
        let grown = self.texture.as_ref().is_none_or(|texture| texture.height() < rows);
        let extent = |height| wgpu::Extent3d { width: FX_TABLE_WIDTH, height, depth_or_array_layers: 1 };
        if grown {
            self.texture = Some(gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("native-fx-table"),
                size: extent(rows.next_power_of_two()),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            }));
        }
        let mut whole = bytes.to_vec();
        whole.resize(rows as usize * ROW_BYTES, 0);
        gpu.queue.write_texture(
            self.texture.as_ref().expect("made above").as_image_copy(),
            &whole,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(ROW_BYTES as u32), rows_per_image: Some(rows) },
            extent(rows),
        );
        stats.uploaded += whole.len() as u64;
        grown
    }
}

/// One part of a kind, drawn once for every live piece of the kind.
struct Part {
    kind: usize,
    name: String,
    address: u32,
    shape: u32,
    defines: FxDefines,
    definition: FxPart,
    vertices: Retained,
    indices: Retained,
    index_count: u32,
    /// The middle of the corner numbers, which the Web player sorts equal orders by as if it were a place.
    middle: [f32; 3],
    born: u64,
}

pub(super) struct Effects2d {
    layout: wgpu::BindGroupLayout,
    shared: wgpu::Buffer,
    tables: [Table; 3],
    group: Option<wgpu::BindGroup>,
    program: Option<u64>,
    parts: Vec<Part>,
    /// Per kind its first place and count, then the slots of the pieces: the copies buffer.
    members: Vec<f32>,
    members_revision: Option<u64>,
    slots: Retained,
    kinds: usize,
}

pub(super) struct EffectDraw {
    part: usize,
    pipeline: Arc<wgpu::RenderPipeline>,
    picture: Arc<wgpu::BindGroup>,
    block: u32,
    copies: std::ops::Range<u32>,
}

fn numbers(bytes: &[u8]) -> Vec<f32> {
    bytes.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().expect("four bytes"))).collect()
}

/// A part in the table, with what declares it.
struct Declared<'a> {
    kind: usize,
    name: String,
    address: usize,
    header: &'a [f32; 12],
    definition: &'a FxPart,
}

/// The parts, from the table's directory and the scene's kinds, in the same order (fx/layout.rs).
fn declared<'a>(s: &'a WorldSnapshot, texels: &'a [f32]) -> R<Vec<Declared<'a>>> {
    let invalid = || "FX_TRANSPORT_INVALID: kinds do not match the table".to_string();
    if texels[0] != FX_LAYOUT as f32 || texels[2] as usize != s.fx_kinds.len() {
        return Err(invalid());
    }
    let entries = texels[4..].chunks_exact(4).take(texels[1] as usize);
    entries
        .map(|entry| {
            let (address, kind, place) = (entry[0] as usize, entry[1] as usize, entry[2] as usize);
            let (kind_name, declared) = s.fx_kinds.iter().nth(kind).ok_or_else(invalid)?;
            let (part_name, definition) = declared.parts.iter().nth(place).ok_or_else(invalid)?;
            let header = texels[address * 4..address * 4 + 12].try_into().expect("twelve floats");
            Ok(Declared { kind, name: format!("{kind_name}.{part_name}"), address, header, definition })
        })
        .collect()
}

/// The program of a part.
fn program<'a>(defines: FxDefines, part: &FxPart, s: &'a WorldSnapshot, seen: bool) -> R<Wanted<'a>> {
    let m = &part.material;
    let material = m.shader.as_deref().map(|id| s.shader_materials.get(id).ok_or_else(|| format!("SHADER_MATERIAL_UNKNOWN: {id}")));
    let look =
        Look { shape: Shape::Effect(defines), material: m.shader.clone(), blend: Blend::of(m.blend), double_sided: m.double_sided, depth: true };
    Ok(Wanted { look, material: material.transpose()?, seen })
}

/// The programs of every kind the scene has, with live pieces or without.
#[cfg(any(target_os = "ios", test))]
pub(super) fn wanted(s: &WorldSnapshot) -> R<Vec<Wanted<'_>>> {
    let Some(wire) = &s.fx_draw else { return Ok(Vec::new()) };
    let (texels, members) = (numbers(&wire.bytes.texels), numbers(&wire.bytes.members));
    let parts = declared(s, &texels)?;
    parts.iter().map(|part| program(FxDefines::new(part.header), part.definition, s, members[2 * part.kind + 1] > 0.)).collect()
}

impl Effects2d {
    pub(super) fn new(gpu: &Gpu, layout: wgpu::BindGroupLayout) -> Self {
        let shared = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("native-fx-shared"),
            size: FX_SHARED_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            layout,
            shared,
            tables: Default::default(),
            group: None,
            program: None,
            parts: Vec::new(),
            members: Vec::new(),
            members_revision: None,
            slots: Retained::default(),
            kinds: 0,
        }
    }

    /// Upload what changed and add every part with live pieces to the frame.
    pub(super) fn prepare(&mut self, s: &WorldSnapshot, frame: &mut Frame<'_>) -> R<()> {
        let Some(wire) = &s.fx_draw else { return Ok(()) };
        self.sync(s, wire, frame)?;
        // A kind's programs are built from the moment the scene has it, so that a hit does not wait for them: beside the
        // frames, for a game's first picture does not wait for them either.
        let wanted = self.parts.iter().map(|part| program(part.defines, &part.definition, s, self.members[2 * part.kind + 1] > 0.));
        let wanted = wanted.collect::<R<Vec<_>>>()?;
        frame.programs.build_ahead(&wanted)?;
        for ((index, part), Wanted { look, material, seen }) in self.parts.iter().enumerate().zip(wanted) {
            if !seen {
                continue;
            }
            let [first, count] = [self.members[2 * part.kind] as u32, self.members[2 * part.kind + 1] as u32];
            let m = &part.definition.material;
            let pipeline = frame.programs.pipeline(&look, material)?;
            let texture = part.definition.texture.as_deref();
            if texture.is_some_and(|id| frame.textures.coming(id)) {
                continue;
            }
            let sampling = Sampling { filter: m.filter, address: m.address };
            let picture = frame.textures.sampled(frame.gpu, texture, sampling);
            let picture = picture.ok_or_else(|| format!("NATIVE_FX_TEXTURE_MISSING: {}", part.name))?;
            let draw = Draw {
                alpha_cutoff: cutoff(m.blend, m.alpha_cutoff),
                textured: texture.is_some(),
                part: part.address,
                depth_bias: m.depth_bias,
                shape: part.shape,
            };
            let block = frame.programs.block(draw, material, |name| m.uniforms.get(name));
            let start = 2 * self.kinds as u32 + first;
            let kind = Kind::Effect(EffectDraw { part: index, pipeline, picture, block, copies: start..start + count });
            let height = frame.view.map_or(part.middle[2], |view| -view.depth(part.middle));
            frame.items.push(Item { order: Order::new(m.blend, m.order, height, part.born), kind });
        }
        Ok(())
    }

    fn sync(&mut self, s: &WorldSnapshot, wire: &FxDraw, frame: &mut Frame<'_>) -> R<()> {
        let bytes = &wire.bytes;
        let mut new = self.group.is_none();
        let sources = [(bytes.program_revision, &bytes.texels), (bytes.revision, &bytes.rows), (bytes.revision, &bytes.records)];
        for (table, (revision, bytes)) in self.tables.iter_mut().zip(sources) {
            new |= table.write(frame.gpu, revision, bytes, frame.stats);
        }
        if new {
            self.bind(frame.gpu);
        }
        if self.program != Some(bytes.program_revision) {
            self.build(s, &numbers(&bytes.texels), frame)?;
            self.program = Some(bytes.program_revision);
            self.members_revision = None;
        }
        if self.members_revision != Some(bytes.revision) {
            self.members = numbers(&bytes.members);
            self.slots.write(frame.gpu, wgpu::BufferUsages::VERTEX, &bytes.members, frame.stats);
            self.members_revision = Some(bytes.revision);
        }
        frame.gpu.queue.write_buffer(&self.shared, 0, &shared(wire));
        Ok(())
    }

    fn bind(&mut self, gpu: &Gpu) {
        let views = self.tables.each_ref().map(|table| table.texture.as_ref().expect("written").create_view(&Default::default()));
        let mut entries: Vec<_> = (0..)
            .zip(&views)
            .map(|(binding, view)| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) })
            .collect();
        entries.push(wgpu::BindGroupEntry { binding: 3, resource: self.shared.as_entire_binding() });
        self.group = Some(gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("native-fx-tables"),
            layout: &self.layout,
            entries: &entries,
        }));
    }

    fn build(&mut self, s: &WorldSnapshot, texels: &[f32], frame: &mut Frame<'_>) -> R<()> {
        let declared = declared(s, texels)?;
        self.kinds = s.fx_kinds.len();
        self.parts.clear();
        for Declared { kind, name, address, header, definition } in declared {
            let (positions, triangles) = part_geometry(header[0] as u32, header[1] as u32, header[2] as u32);
            let (mut vertices, mut indices) = (Retained::default(), Retained::default());
            vertices.write(frame.gpu, wgpu::BufferUsages::VERTEX, bytemuck::cast_slice(&positions), frame.stats);
            indices.write(frame.gpu, wgpu::BufferUsages::INDEX, bytemuck::cast_slice(&triangles), frame.stats);
            self.parts.push(Part {
                kind,
                name,
                address: address as u32,
                shape: header[0] as u32,
                defines: FxDefines::new(header),
                definition: definition.clone(),
                vertices,
                indices,
                index_count: triangles.len() as u32,
                middle: middle(&positions),
                born: frame.born(),
            });
        }
        Ok(())
    }

    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, draw: &EffectDraw, programs: &Programs, in_3d: bool, stats: &mut Stats) {
        let part = &self.parts[draw.part];
        pass.set_pipeline(&draw.pipeline);
        programs.bind(pass, draw.block, in_3d);
        pass.set_bind_group(2, &*draw.picture, &[]);
        pass.set_bind_group(3, self.group.as_ref().expect("bound in prepare"), &[]);
        pass.set_vertex_buffer(0, part.vertices.get().slice(..));
        pass.set_vertex_buffer(1, self.slots.get().slice(..));
        pass.set_index_buffer(part.indices.get().slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..part.index_count, 0, draw.copies.clone());
        let count = draw.copies.len() as u64;
        stats.draws += 1;
        stats.submitted += count;
        stats.triangles += u64::from(part.index_count / 3) * count;
    }
}

/// The clocks as two floats each, whose sum is the time, then the numbers of `FxShared`.
fn shared(wire: &FxDraw) -> Vec<u8> {
    let mut floats = vec![0f32; 4 * MAX_FX_CLOCKS];
    for (pair, time) in floats.chunks_exact_mut(4).zip(&wire.clocks) {
        pair[0] = *time as f32;
        pair[1] = (*time - f64::from(pair[0])) as f32;
    }
    let ints = [FX_TABLE_WIDTH as i32, i32::from(wire.z_up), SLOTS as i32, 0];
    let mut bytes = bytemuck::cast_slice(&floats).to_vec();
    bytes.extend_from_slice(bytemuck::cast_slice(&ints));
    bytes
}

/// The middle of the box around `positions`.
fn middle(positions: &[[f32; 3]]) -> [f32; 3] {
    std::array::from_fn(|axis| {
        let values = || positions.iter().map(|position| position[axis]);
        (values().fold(f32::MAX, f32::min) + values().fold(f32::MIN, f32::max)) * 0.5
    })
}

/// `fxPartGeometry` of fx.js: per instance, (instance, a, b) for every vertex, and the triangles that join them.
fn part_geometry(shape: u32, count: u32, resolution: u32) -> (Vec<[f32; 3]>, Vec<u32>) {
    let (mut positions, mut triangles) = (Vec::new(), Vec::new());
    for instance in 0..count {
        let first = positions.len() as u32;
        let mut vertex = |a: u32, b: u32| positions.push([instance as f32, a as f32, b as f32]);
        match shape {
            0 => {
                [(0, 0), (1, 0), (1, 1), (0, 1)].into_iter().for_each(|(a, b)| vertex(a, b));
                triangles.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
            }
            2 => {
                vertex(0, 0);
                (0..=resolution).for_each(|s| vertex(s, 1));
                triangles.extend((0..resolution).flat_map(|s| [first, first + 1 + s, first + 2 + s]));
            }
            _ => {
                let stations = if shape == 1 { resolution + 1 } else { resolution };
                (0..stations).for_each(|s| [0, 1].into_iter().for_each(|side| vertex(s, side)));
                triangles.extend((0..stations - 1).flat_map(|s| [0, 2, 1, 1, 2, 3].map(|i| first + 2 * s + i)));
            }
        }
    }
    (positions, triangles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_have_the_web_players_vertices() {
        let (positions, triangles) = part_geometry(0, 2, 0);
        assert_eq!((positions.len(), positions[4]), (8, [1., 0., 0.]));
        assert_eq!(triangles[6..], [4, 5, 6, 4, 6, 7]);
        let (ring, triangles) = part_geometry(1, 1, 8);
        assert_eq!((ring.len(), triangles.len()), (18, 48));
        let (ribbon, triangles) = part_geometry(3, 1, 8);
        assert_eq!((ribbon.len(), triangles.len(), &triangles[..6]), (16, 42, &[0, 2, 1, 1, 2, 3][..]));
        let (disc, triangles) = part_geometry(2, 1, 8);
        assert_eq!((disc.len(), triangles.len()), (10, 24));
        // As three.js centers their bounding sphere: what equal orders are sorted by.
        assert_eq!(middle(&positions), [0.5, 0.5, 0.5]);
        assert_eq!(middle(&part_geometry(3, 5, 8).0), [2., 3.5, 0.5]);
    }

    #[test]
    fn a_long_clock_keeps_its_fraction() {
        let time = 7_200.123_456_7;
        let bytes = Arc::new(unone_engine::fx::FxDrawBytes::default());
        let wire = FxDraw { z_up: true, clocks: vec![0., time], bytes };
        let floats = numbers(&shared(&wire));
        assert!((f64::from(floats[4]) + f64::from(floats[5]) - time).abs() < 1e-9);
        assert_eq!(shared(&wire).len(), FX_SHARED_BYTES);
    }
}
