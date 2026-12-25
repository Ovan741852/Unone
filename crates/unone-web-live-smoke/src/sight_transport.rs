//! What the page draws of the runtime meshes: the answer of `unone_engine::sight` for the published camera, worked out
//! here and sent beside the world, so that a page neither looks for the copies in the picture nor decides how detailed
//! each one is. A mesh drawn whole has no row. Presentation only, never in the canonical world or its digest.
use super::*;
use std::{cell::Cell, collections::BTreeMap, sync::Arc};
use unone_engine::sight::{Ball, View, packed_copies, shown};

/// The copies of one mesh that are drawn.
#[derive(Clone, PartialEq)]
pub(super) struct Row {
    /// How many are in full detail, then how many in each of the mesh's levels.
    counts: Vec<u32>,
    /// Their numbers in that order, u16LE; None for a mesh of one copy, which has no other.
    copies: Option<Arc<[u8]>>,
}
impl Row {
    /// Whether a page that holds the other has this one: equal, and at the same place in memory.
    pub(super) fn is(&self, other: &Self) -> bool {
        self.counts == other.counts
            && match (&self.copies, &other.copies) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (a, b) => a.is_none() && b.is_none(),
            }
    }
}
#[derive(Default)]
struct State {
    /// The published rows, whose bytes a page may read as long as the row is the same.
    rows: BTreeMap<String, Row>,
    /// The ball around the vertices of each mesh, by its revision; None for one that has just changed.
    balls: BTreeMap<String, (u64, Option<Ball>)>,
}
thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    static ASPECT: Cell<f64> = const { Cell::new(16. / 9.) };
}

/// The picture's shape, before a runtime publishes its world.
pub(super) fn set_aspect(aspect: f64) {
    ASPECT.with(|cell| cell.set(aspect));
}
/// A page rounds its canvas to whole pixels: what is this much beyond the picture's sides counts as in it.
const WIDER: f64 = 1.01;

/// One publication's rows, private until its envelope is written.
#[derive(Default)]
pub(super) struct Prepared {
    pub(super) rows: BTreeMap<String, Row>,
    /// The shape they hold for; None when nobody looked, and the page draws every copy.
    aspect: Option<f64>,
}
impl Prepared {
    /// Looks through the 3D camera, for a page that reads memory views. Bent ground reaches into the picture from outside.
    pub(super) fn prepare(snapshot: &WorldSnapshot) -> Self {
        let camera = snapshot.camera3d.as_ref().filter(|camera| camera.curvature == 0. && INSTANCE_MEMORY.with(Cell::get));
        let Some(camera) = camera.filter(|_| !snapshot.geometry3d.is_empty()) else {
            return Self::default();
        };
        let aspect = ASPECT.with(Cell::get);
        let view = View::new(camera, (aspect * camera.rect.map_or(1., |rect| rect.width / rect.height) * WIDER) as f32);
        STATE.with(|state| {
            let State { rows: published, balls } = &mut *state.borrow_mut();
            balls.retain(|id, _| snapshot.geometry3d.contains_key(id));
            let mut rows = BTreeMap::new();
            for (id, mesh) in snapshot.geometry3d.iter().filter(|(_, mesh)| mesh.visible) {
                let stage =
                    mesh.material.shader.as_ref().and_then(|id| snapshot.shader_materials.get(id)).is_some_and(|m| m.vertex.is_some());
                let Some(ball) = Ball::of(mesh, stage, || vertices_ball(balls, id, mesh)) else { continue };
                let listed;
                let (copies, count) = match &mesh.instances {
                    Some(packed) => (&packed.bytes[..], packed.count),
                    None => {
                        listed = packed_copies(&mesh.transforms, &[]);
                        (&listed[..], mesh.transforms.len())
                    }
                };
                let Some(found) = shown(copies, ball, &view, mesh.drawn_levels()) else { continue };
                let numbers = || found.copies.iter().flat_map(|copy| copy.to_le_bytes()).collect::<Vec<u8>>().into();
                let row = Row { counts: found.counts, copies: (count > 1).then(numbers) };
                // An equal row stays the one the page may still have to read.
                let row = published.get(id).filter(|published| **published == row).cloned().unwrap_or(row);
                rows.insert(id.clone(), row);
            }
            Self { rows, aspect: Some(aspect) }
        })
    }
    pub(super) fn commit(self) {
        STATE.with(|state| state.borrow_mut().rows = self.rows);
    }
    pub(super) fn leases(&self) -> impl Iterator<Item = Arc<[u8]>> + '_ {
        self.rows.values().filter_map(|row| row.copies.clone())
    }
    /// Writes the presented world's fields.
    pub(super) fn serialize_fields<S: serde::ser::SerializeStruct>(
        &self,
        change: Option<&table_transport::Change<'_>>,
        world: &mut S,
    ) -> Result<(), S::Error> {
        let Some(aspect) = self.aspect else { return Ok(()) };
        world.serialize_field("geometry3d_shown_aspect", &aspect)?;
        world.serialize_field("geometry3d_shown", &Rows(&self.rows, change))
    }
}

/// The ball around a mesh's vertices. One that changes tick after tick is not measured, only drawn.
fn vertices_ball(balls: &mut BTreeMap<String, (u64, Option<Ball>)>, id: &str, mesh: &unone_engine::Geometry3D) -> Option<Ball> {
    let measure = || Some(Ball::around(&mesh.vertices, mesh.vertices.len() / mesh.vertex_count().max(1)));
    match balls.get_mut(id) {
        None => {
            let ball = measure();
            balls.insert(id.to_owned(), (mesh.revision, ball));
            ball
        }
        Some((revision, ball)) if *revision == mesh.revision => {
            *ball = ball.or_else(measure);
            *ball
        }
        Some(known) => {
            *known = (mesh.revision, None);
            None
        }
    }
}

struct Rows<'a>(&'a BTreeMap<String, Row>, Option<&'a table_transport::Change<'a>>);
impl Serialize for Rows<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct View {
            offset: usize,
            byte_length: usize,
        }
        #[derive(Serialize)]
        struct Entry<'a> {
            counts: &'a [u32],
            #[serde(skip_serializing_if = "Option::is_none")]
            memory: Option<View>,
        }
        serializer.collect_map(table_transport::rows(self.0, self.1).map(|(id, row)| {
            let memory = row.copies.as_ref().map(|copies| View { offset: copies.as_ptr() as usize, byte_length: copies.len() });
            (id, Entry { counts: &row.counts, memory })
        }))
    }
}

/// A new project's meshes are others.
pub(super) fn clear() {
    STATE.with(|state| *state.borrow_mut() = State::default());
}

#[cfg(test)]
mod tests {
    use super::*;
    fn output() -> serde_json::Value {
        OUTPUT.with(|bytes| serde_json::from_slice(&bytes.borrow()).unwrap())
    }
    fn tick() -> serde_json::Value {
        assert_eq!(super::super::unone_web_tick(), 0, "{}", output());
        output()
    }
    /// The numbers a row's memory view holds, read as the page would.
    fn numbers(row: &serde_json::Value) -> Vec<u16> {
        let [offset, length] = ["offset", "byte_length"].map(|key| row["memory"][key].as_u64().unwrap() as usize);
        let lease =
            INSTANCE_BUFFERS.with(|leases| leases.borrow().iter().find(|b| b.as_ptr() as usize == offset).cloned()).expect("leased");
        assert_eq!(lease.len(), length);
        lease.chunks_exact(2).map(|n| u16::from_le_bytes([n[0], n[1]])).collect()
    }
    /// Triangles of radius 0.5 along x, twenty before the camera: 'row' at -50, 0, 6 and 50; 'one' and 'near' alone, 'far'
    /// alone and out of sight; 'free' has a vertex stage. Tick 2 moves the camera to x = 50, tick 4 bends the ground.
    fn load() {
        let script = r#"local v=buffer.create(3*36);local ix=buffer.create(12);local n=0
   for i,at in {{-.4,0},{.4,0},{0,.6}} do buffer.writef32(v,(i-1)*36,at[1]);buffer.writef32(v,(i-1)*36+4,at[2]);buffer.writeu32(ix,(i-1)*4,i-1) end
   local quad=buffer.create(24);for i,k in {0,1,2,2,1,0} do buffer.writeu32(quad,(i-1)*4,k) end
   local function camera(api,x,curvature) api.camera.setTransform({projection='perspective',position={x=x,y=0,z=20},target={x=x,y=0,z=0},fovDegrees=60,curvature=curvature}) end
   return {start=function(api) camera(api,0,0)
     for _,id in {'row','one','near','far'} do api.geometry3d.set(id,{vertices=v,indices=quad}) end
     api.geometry3d.setTransforms('row',{{position={x=-50,y=0,z=0}},{position={x=0,y=0,z=0}},{position={x=6,y=0,z=8}},{position={x=50,y=0,z=0}}})
     api.geometry3d.setTransform('far',{position={x=50,y=0,z=0}})
     for _,id in {'row','one'} do api.geometry3d.setLevels(id,{{indices=ix,size=.05}}) end end,
    update=function(api) n+=1
     if n==2 then camera(api,50,0) elseif n==4 then camera(api,50,.01) end end}"#;
        let bytes = serde_json::to_vec(&serde_json::json!({"config":{"name":"sight","entry_script":"main.luau"},"script":script})).unwrap();
        assert_eq!(unsafe { super::super::unone_web_load_project(bytes.as_ptr(), bytes.len(), 42) }, 0, "{}", output());
        assert_eq!(super::super::unone_web_set_viewport_aspect(1.0), 0);
    }

    #[test]
    fn a_page_is_told_which_copies_its_camera_sees_and_in_which_detail() {
        load();
        assert!(tick()["world"].get("geometry3d_shown").is_none(), "a page that takes complete JSON draws everything");
        assert_eq!(super::super::unone_web_set_instance_transport(1), 0);
        let world = &output()["world"];
        assert_eq!(world["geometry3d_shown_aspect"], 1.0);
        let shown = world["geometry3d_shown"].as_object().unwrap();
        // Of the picture's height a copy covers 0.0433 at 20 away and more at 13: the row's second is in its level, the third whole.
        assert_eq!((&shown["row"]["counts"], numbers(&shown["row"])), (&serde_json::json!([1, 1]), vec![2, 1]));
        assert_eq!(shown["one"], serde_json::json!({"counts": [0, 1]}), "a mesh of one copy has no numbers to tell");
        assert_eq!(shown["far"], serde_json::json!({"counts": [0]}));
        assert!(!shown.contains_key("near"), "what is drawn whole has no row");
        assert_eq!(world["geometry3d"]["row"]["levels"][0]["index_count"], 3);
    }

    #[test]
    fn unchanged_rows_keep_their_bytes_and_changed_ones_travel_by_difference() {
        load();
        assert_eq!(super::super::unone_web_set_observation_digest(0), 0);
        assert_eq!(super::super::unone_web_set_instance_transport(1), 0);
        table_transport::unone_web_world_tables_read(0);
        assert_eq!(ui_transport::unone_web_set_ui_transport(1), 0);
        let first = output()["world"]["geometry3d_shown"]["row"].clone();
        table_transport::unone_web_world_tables_read(1);
        assert_eq!(tick()["world"]["geometry3d_shown"], serde_json::json!({}));
        assert_eq!(numbers(&first), [2, 1], "still readable for a page that draws only now");
        table_transport::unone_web_world_tables_read(2);
        let moved = tick();
        // At x = 50 only the row's last is in sight, as is the one that was not; and now 'one' and 'near' are not.
        let shown = &moved["world"]["geometry3d_shown"];
        assert_eq!((&shown["row"]["counts"], numbers(&shown["row"])), (&serde_json::json!([0, 1]), vec![3]));
        assert_eq!(moved["world_tables"]["removed"], serde_json::json!({"geometry3d_shown": ["far"]}));
        assert_eq!((&shown["one"]["counts"], &shown["near"]["counts"]), (&serde_json::json!([0, 0]), &serde_json::json!([0])));
        table_transport::unone_web_world_tables_read(3);
        tick();
        table_transport::unone_web_world_tables_read(4);
        let bent = tick();
        assert!(bent["world"].get("geometry3d_shown_aspect").is_none(), "bent ground is drawn whole");
        assert_eq!(bent["world_tables"]["removed"]["geometry3d_shown"], serde_json::json!(["near", "one", "row"]));
    }

    #[test]
    fn a_mesh_that_changes_every_tick_is_not_measured() {
        load();
        let runtime = |f: &mut dyn FnMut(WorldSnapshot)| RUNTIME.with(|r| f(r.borrow().as_ref().unwrap().observe()));
        runtime(&mut |snapshot| {
            let mut mesh = snapshot.geometry3d["far"].clone();
            let mut balls = BTreeMap::new();
            let ball = vertices_ball(&mut balls, "far", &mesh);
            assert!((ball.unwrap().radius - 0.5).abs() < 1e-6);
            mesh.revision += 100;
            assert_eq!(vertices_ball(&mut balls, "far", &mesh), None, "it may be another again");
            assert_eq!(vertices_ball(&mut balls, "far", &mesh), ball);
        });
    }
}
