//! The canonical world serialized through a top-level field filter: the
//! canonical encoding with each field's byte span, the retained wire's
//! presented world, and the instance world of complete-JSON publications.
use super::byte_transport::{
    DataTextureTransport, FxTransport, Geometry3DInstanceTransport, Geometry3DPlacementTransport, Geometry3DTransport, InstanceTransport,
    MaterialTransport, UniformTransport,
};
use super::table_transport::{Prepared as Tables, TABLES};
use super::*;
use std::cell::Cell;
// Delegate the complete canonical struct and filter only its top-level
// registry, UI and leased fields. Nested values serialize through the original
// serializer, so this needs no second field inventory or hidden serialization mode.
/// Which crowded fields travel in memory beside the JSON instead of inside it.
#[derive(Clone, Copy, Default)]
pub(super) struct Packed {
    pub(super) entities: bool,
    pub(super) particles: bool,
    pub(super) tables: bool,
}
// Fields: the snapshot, whether its UI travels as a lease, the leased world fields,
// the fields that travel packed, the tables that travel by difference, and what is shown of the meshes.
pub(super) struct Presentation<'a>(
    pub(super) &'a WorldSnapshot,
    pub(super) bool,
    pub(super) &'a super::world_transport::Prepared,
    pub(super) Packed,
    pub(super) Option<&'a Tables<'a>>,
    pub(super) &'a super::sight_transport::Prepared<'a>,
);
impl Serialize for Presentation<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let hidden = usize::from(!self.0.ui_image_batches.is_empty()) + usize::from(self.1 && self.0.ui.is_some()) + self.2.len();
        self.0.serialize(WorldSerializer {
            serializer,
            fields: Fields {
                hide_registry: true,
                hide_ui: self.1,
                instances: Some(self.0),
                leased: Some(self.2),
                packed_entities: self.3.entities.then_some(self.0),
                packed_particles: self.3.particles,
                tables: self.4,
                sight: Some(self.5),
                ..Fields::default()
            },
            field_count: hidden,
        })
    }
}
/// The canonical world with only its instance batches in transport form, for
/// publications without the retained UI wire.
pub(super) struct InstanceWorld<'a>(pub(super) &'a WorldSnapshot, pub(super) &'a super::sight_transport::Prepared<'a>);
impl Serialize for InstanceWorld<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let fields = Fields { instances: Some(self.0), sight: Some(self.1), ..Fields::default() };
        self.0.serialize(WorldSerializer { serializer, fields, field_count: 0 })
    }
}
/// Byte span of each top-level field value in the canonical encoding.
pub(super) type Spans = Vec<(&'static str, usize, usize)>;
pub(super) fn span(spans: &Spans, key: &str) -> Option<(usize, usize)> {
    spans.iter().find(|(k, ..)| *k == key).map(|&(_, start, end)| (start, end))
}
#[derive(Clone, Copy)]
struct Capture<'a> {
    position: &'a Cell<usize>,
    spans: &'a RefCell<Spans>,
    observations: &'a unone_engine::ObservationFields,
}
#[derive(Clone, Copy, Default)]
struct Fields<'a> {
    hide_registry: bool,
    hide_ui: bool,
    capture: Option<Capture<'a>>,
    instances: Option<&'a WorldSnapshot>,
    leased: Option<&'a super::world_transport::Prepared>,
    packed_entities: Option<&'a WorldSnapshot>,
    packed_particles: bool,
    packed_tables: bool,
    tables: Option<&'a Tables<'a>>,
    sight: Option<&'a super::sight_transport::Prepared<'a>>,
    ui: Option<&'a super::ui_node_encoding::Encoded>,
    children: Option<&'a super::ui_node_encoding::Encoded>,
}
/// The screen as its own encoding writes it, with the children that are kept.
struct KeptScreen<'a>(&'a unone_engine::UiTree, &'a super::ui_node_encoding::Encoded);
impl Serialize for KeptScreen<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let fields = Fields { children: Some(self.1), ..Fields::default() };
        self.0.serialize(WorldSerializer { serializer, fields, field_count: 0 })
    }
}
struct KeptChildren<'a>(&'a super::ui_node_encoding::Encoded);
impl Serialize for KeptChildren<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.children.iter().map(|child| &**child))
    }
}
impl Fields<'_> {
    fn skips(self, key: &str) -> bool {
        (self.hide_registry && key == "ui_image_batches") || (self.hide_ui && key == "ui") || self.leased.is_some_and(|l| l.leases(key))
    }
}
struct CapturedValue<'a, T: ?Sized> {
    key: &'static str,
    value: &'a T,
    capture: Capture<'a>,
}
impl<T: Serialize + ?Sized> Serialize for CapturedValue<'_, T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // SerializeStruct has already written the key and colon. Only
        // top-level values pass through this wrapper; nested fields are untouched.
        let start = self.capture.position.get();
        let result = self.value.serialize(serializer)?;
        self.capture.spans.borrow_mut().push((self.key, start, self.capture.position.get()));
        Ok(result)
    }
}
struct WorldSerializer<'a, S> {
    serializer: S,
    fields: Fields<'a>,
    field_count: usize,
}
struct FilterStruct<'a, S> {
    serializer: S,
    fields: Fields<'a>,
}
impl<S: serde::ser::SerializeStruct> FilterStruct<'_, S> {
    /// A field as it is, noted by the capture if there is one.
    fn write<T: Serialize + ?Sized>(&mut self, key: &'static str, value: &T) -> Result<(), S::Error> {
        match self.fields.capture {
            Some(capture) => self.serializer.serialize_field(key, &CapturedValue { key, value, capture }),
            None => self.serializer.serialize_field(key, value),
        }
    }

    /// A field of the world the page draws, whose large tables go as leases.
    fn present<T: Serialize + ?Sized>(&mut self, key: &'static str, value: &T) -> Result<(), S::Error> {
        let change = self.fields.tables.and_then(|tables| tables.change(key));
        // Small observations stay inline in the presented world; they follow the same declared keys.
        if key == "observations"
            && let Some(world) = self.fields.instances
            && let Some(keys) = unone_engine::host_observation_keys()
        {
            self.serializer.serialize_field(key, &world.observations.compact_json_for(Some(&keys)))
        } else if key == "instances3d"
            && let Some(world) = self.fields.instances
        {
            self.serializer.serialize_field(key, &InstanceTransport(world))
        } else if key == "camera"
            && let Some(sight) = self.fields.sight
        {
            // The presented world also carries what the camera sees.
            self.serializer.serialize_field(key, value)?;
            sight.serialize_fields(self.fields.tables, &mut self.serializer)
        } else if key == "geometry3d"
            && let Some(sight) = self.fields.sight
        {
            self.serializer.serialize_field(key, &Geometry3DTransport(&sight.meshes, change))
        } else if key == "geometry3d_instances"
            && let Some(sight) = self.fields.sight
        {
            self.serializer.serialize_field(key, &Geometry3DInstanceTransport(&sight.meshes, change))
        } else if key == "geometry3d_placements"
            && let Some(sight) = self.fields.sight.filter(|sight| change.is_some() || sight.meshes.joined())
        {
            self.serializer.serialize_field(key, &Geometry3DPlacementTransport(&sight.meshes, change))
        } else if key == "data_textures"
            && let Some(world) = self.fields.instances
        {
            self.serializer.serialize_field(key, &DataTextureTransport(world, change))
        } else if key == "shader_materials"
            && let Some(world) = self.fields.instances
            && let (Some(materials), Some(values)) = (change, self.fields.tables.and_then(|tables| tables.change("shader_uniforms")))
        {
            self.serializer.serialize_field(key, &MaterialTransport(world, materials))?;
            self.serializer.serialize_field("shader_uniforms", &UniformTransport(world, values))
        } else if key == "fx"
            && let Some(world) = self.fields.instances
            && let Some(draw) = &world.fx_draw
        {
            // The presented world also carries what effects are drawn from.
            self.serializer.serialize_field(key, value)?;
            self.serializer.serialize_field("fx_draw", &FxTransport(draw))
        } else {
            self.serializer.serialize_field(key, value)
        }
    }
}
impl<S: serde::ser::SerializeStruct> serde::ser::SerializeStruct for FilterStruct<'_, S> {
    type Ok = S::Ok;
    type Error = S::Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, key: &'static str, value: &T) -> Result<(), Self::Error> {
        if self.fields.skips(key) {
            Ok(())
        } else if key == "children"
            && let Some(kept) = self.fields.children
        {
            self.serializer.serialize_field(key, &KeptChildren(kept))
        } else if key == "ui"
            && let (Some(kept), Some(capture)) = (self.fields.ui, self.fields.capture)
        {
            let screen = KeptScreen(kept.tree(), kept);
            self.serializer.serialize_field(key, &CapturedValue { key, value: &screen, capture })
        } else if key == "particles" && self.fields.packed_particles {
            let none: &[(); 0] = &[];
            self.write(key, none)
        } else if self.fields.packed_tables && TABLES.contains(&key) {
            // The canonical bytes are only there to cut leases from, and these tables have none.
            self.serializer.serialize_field(key, &serde_json::Map::new())
        } else if key == "entities"
            && let Some(world) = self.fields.packed_entities
        {
            self.write(key, &super::entity_pose_transport::Remainder(&world.entities))
        } else if key == "observations"
            && let Some(capture) = self.fields.capture
        {
            // The page may read only some keys; a digest (complete world) never filters.
            let keys = unone_engine::host_observation_keys();
            self.write(key, &capture.observations.compact_json_for(keys.as_deref()))
        } else if self.fields.capture.is_some() {
            self.write(key, value)
        } else {
            self.present(key, value)
        }
    }
    fn skip_field(&mut self, key: &'static str) -> Result<(), Self::Error> {
        if self.fields.skips(key) { Ok(()) } else { self.serializer.skip_field(key) }
    }
    fn end(self) -> Result<Self::Ok, Self::Error> {
        self.serializer.end()
    }
}
macro_rules! forward_values{
    ($($name:ident($($argument:ident:$kind:ty),*));*$(;)?)=>{$(
        fn $name(self,$($argument:$kind),*)->Result<Self::Ok,Self::Error>{self.serializer.$name($($argument),*)}
    )*};
}
impl<'a, S: serde::Serializer> serde::Serializer for WorldSerializer<'a, S> {
    type Ok = S::Ok;
    type Error = S::Error;
    type SerializeSeq = S::SerializeSeq;
    type SerializeTuple = S::SerializeTuple;
    type SerializeTupleStruct = S::SerializeTupleStruct;
    type SerializeTupleVariant = S::SerializeTupleVariant;
    type SerializeMap = S::SerializeMap;
    type SerializeStruct = FilterStruct<'a, S::SerializeStruct>;
    type SerializeStructVariant = S::SerializeStructVariant;
    forward_values! {
        serialize_bool(value:bool);serialize_i8(value:i8);serialize_i16(value:i16);serialize_i32(value:i32);serialize_i64(value:i64);serialize_i128(value:i128);
        serialize_u8(value:u8);serialize_u16(value:u16);serialize_u32(value:u32);serialize_u64(value:u64);serialize_u128(value:u128);
        serialize_f32(value:f32);serialize_f64(value:f64);serialize_char(value:char);serialize_str(value:&str);serialize_bytes(value:&[u8]);
        serialize_none();serialize_unit();serialize_unit_struct(name:&'static str);serialize_unit_variant(name:&'static str,index:u32,variant:&'static str)
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<Self::Ok, Self::Error> {
        self.serializer.serialize_some(value)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, name: &'static str, value: &T) -> Result<Self::Ok, Self::Error> {
        self.serializer.serialize_newtype_struct(name, value)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error> {
        self.serializer.serialize_newtype_variant(name, index, variant, value)
    }
    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        self.serializer.serialize_seq(len)
    }
    fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple, Self::Error> {
        self.serializer.serialize_tuple(len)
    }
    fn serialize_tuple_struct(self, name: &'static str, len: usize) -> Result<Self::SerializeTupleStruct, Self::Error> {
        self.serializer.serialize_tuple_struct(name, len)
    }
    fn serialize_tuple_variant(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        self.serializer.serialize_tuple_variant(name, index, variant, len)
    }
    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        self.serializer.serialize_map(len)
    }
    fn serialize_struct(self, name: &'static str, len: usize) -> Result<Self::SerializeStruct, Self::Error> {
        self.serializer
            .serialize_struct(name, len.saturating_sub(self.field_count))
            .map(|serializer| FilterStruct { serializer, fields: self.fields })
    }
    fn serialize_struct_variant(
        self,
        name: &'static str,
        index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        self.serializer.serialize_struct_variant(name, index, variant, len)
    }
    fn collect_str<T: std::fmt::Display + ?Sized>(self, value: &T) -> Result<Self::Ok, Self::Error> {
        self.serializer.collect_str(value)
    }
    fn is_human_readable(&self) -> bool {
        self.serializer.is_human_readable()
    }
}
struct CountingWriter<'a> {
    bytes: &'a mut Vec<u8>,
    position: &'a Cell<usize>,
}
impl std::io::Write for CountingWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.bytes.extend_from_slice(bytes);
        self.position.set(self.bytes.len());
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
// The particle registry and shader materials are most of a typical canonical world and rarely change; they are
// `unone_engine::Shared`, which writes its kept canonical bytes again while snapshots share it.
pub(super) fn canonical(bytes: &mut Vec<u8>, snapshot: &WorldSnapshot, packed: Packed) -> Result<Spans, String> {
    bytes.clear();
    let position = Cell::new(0);
    let spans = RefCell::new(Vec::with_capacity(40));
    let ui = match snapshot.ui.as_ref().filter(|_| !observation_digest_enabled()) {
        Some(tree) => Some(super::ui_node_encoding::encode(tree)?),
        None => None,
    };
    let mut serializer = serde_json::Serializer::new(CountingWriter { bytes, position: &position });
    snapshot
        .serialize(WorldSerializer {
            serializer: &mut serializer,
            fields: Fields {
                capture: Some(Capture { position: &position, spans: &spans, observations: &snapshot.observations }),
                packed_entities: packed.entities.then_some(snapshot),
                packed_particles: packed.particles,
                packed_tables: packed.tables,
                ui: ui.as_deref(),
                ..Fields::default()
            },
            field_count: 0,
        })
        .map_err(|e| e.to_string())?;
    Ok(spans.into_inner())
}
