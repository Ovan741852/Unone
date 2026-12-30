//! Painter-ordered sprite instances. Batch only adjacent textures: regrouping
//! all sprites by texture would change alpha blending and equal-layer order.
use std::collections::BTreeMap;
use unone_engine::{EntitySnapshot, SpriteData};

/// Center, size, rotation, layer, the sheet cell as u, v, du, dv (du is
/// negative for a mirrored sprite), then opacity.
pub type Instance = [f32; 11];

/// Neighbouring sprites that draw alike: one picture, one layer, one material.
pub struct Run {
    pub asset: String,
    pub layer: i32,
    pub material: Option<String>,
    /// The entity whose own uniform values the material reads (a prepared appearance, `api.sprite`).
    pub owner: Option<String>,
    pub start: u32,
    pub count: u32,
}

#[derive(Default)]
pub struct Frame {
    instances: Vec<Instance>,
    runs: Vec<Run>,
}

fn instance(entity: &EntitySnapshot, sprite: &SpriteData) -> Instance {
    let [u, v, du, dv] = sprite.cell_rect();
    // Mirror by sampling the cell right to left; size and scale stay positive.
    let (u, du) = if sprite.flip_x { (u + du, -du) } else { (u, du) };
    [
        entity.transform.x as f32,
        entity.transform.y as f32,
        (sprite.size.x * entity.scale.x) as f32,
        (sprite.size.y * entity.scale.y) as f32,
        entity.rotation as f32,
        sprite.layer as f32,
        u,
        v,
        du,
        dv,
        sprite.opacity as f32,
    ]
}

impl Frame {
    pub fn instances(&self) -> &[Instance] {
        &self.instances
    }
    pub fn runs(&self) -> &[Run] {
        &self.runs
    }
    #[cfg(test)]
    pub fn prepare(&mut self, entities: &BTreeMap<String, EntitySnapshot>) {
        self.prepare_selected(entities, |_|true);
    }
    /// The sprite at `start` joins the last of this frame's `run_count` runs, or starts one in the room of an old run.
    fn extend_runs(&mut self, run_count: &mut usize, start: u32, sprite: &SpriteData, material: &Option<String>, owner: Option<&String>) {
        if let Some(last) = self.runs[..*run_count].last_mut()
            && last.asset == sprite.asset
            && last.layer == sprite.layer
            && last.material == *material
            && last.owner.as_ref() == owner
        {
            last.count += 1;
        } else {
            if let Some(run) = self.runs.get_mut(*run_count) {
                run.asset.clone_from(&sprite.asset);
                run.layer = sprite.layer;
                run.material.clone_from(material);
                run.owner = owner.cloned();
                run.start = start;
                run.count = 1;
            } else {
                self.runs.push(Run {
                    asset: sprite.asset.clone(),
                    layer: sprite.layer,
                    material: material.clone(),
                    owner: owner.cloned(),
                    start,
                    count: 1,
                });
            }
            *run_count += 1;
        }
    }
    pub fn prepare_selected(&mut self, entities: &BTreeMap<String, EntitySnapshot>, drawable: impl Fn(&EntitySnapshot)->bool) {
        let mut ordered: Vec<_> = entities
            .iter()
            .filter_map(|(id, entity)| {
                entity
                    .sprite
                    .as_ref()
                    .filter(|sprite| sprite.visible && drawable(entity))
                    .map(|sprite| (id, entity, sprite))
            })
            .collect();
        // Borrow IDs. The old draw-time sort cloned an ID at every comparison.
        // Layer, then the finite order inside it, then the entity id.
        ordered.sort_unstable_by(|a, b| a.2.layer.cmp(&b.2.layer)
            .then(a.2.order.total_cmp(&b.2.order)).then(a.0.cmp(b.0)));
        self.instances.clear();
        let mut run_count = 0;
        for (id, entity, sprite) in ordered {
            let start = self.instances.len() as u32;
            self.instances.push(instance(entity, sprite));
            let owner = (entity.shader_material.is_some() && entity.sprite_appearance.is_some()).then_some(id);
            self.extend_runs(&mut run_count, start, sprite, &entity.shader_material, owner);
        }
        self.runs.truncate(run_count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unone_engine::EngineRuntime;

    #[test]
    fn batching_preserves_paint_order_and_handles_visibility_removal_and_growth() {
        let scene = serde_json::from_value(serde_json::json!({"entities": [
            {"id":"2", "transform":{"x":2,"y":0}, "sprite":{"asset":"a","layer":0}},
            {"id":"10", "transform":{"x":10,"y":0}, "sprite":{"asset":"b","layer":0}},
            {"id":"back", "transform":{"x":-1,"y":0}, "sprite":{"asset":"a","layer":-1}},
            {"id":"3", "transform":{"x":3,"y":0}, "sprite":{"asset":"a","layer":0}},
            {"id":"hidden", "sprite":{"asset":"missing","visible":false}}
        ]}))
        .unwrap();
        let runtime = EngineRuntime::load_source(
            "sprites",
            "main.luau",
            "return {start=function(api) end,update=function(api,dt) end}",
            Some(scene),
        )
        .unwrap();
        let mut entities = runtime.observe().entities;
        let mut frame = Frame::default();
        frame.prepare(&entities);
        assert_eq!(
            frame.instances.iter().map(|v| v[0]).collect::<Vec<_>>(),
            [-1., 10., 2., 3.]
        );
        assert_eq!(
            frame
                .runs
                .iter()
                .map(|r| (r.asset.as_str(), r.start, r.count))
                .collect::<Vec<_>>(),
            [("a", 0, 1), ("b", 1, 1), ("a", 2, 2)]
        );
        entities
            .get_mut("10")
            .unwrap()
            .sprite
            .as_mut()
            .unwrap()
            .visible = false;
        frame.prepare(&entities);
        let runs: Vec<_> = frame.runs.iter().map(|r| (r.layer, r.start, r.count)).collect();
        assert_eq!(runs, [(-1, 0, 1), (0, 1, 2)], "a run ends with its layer");
        let entity = entities["2"].clone();
        entities.clear();
        frame.prepare(&entities);
        assert!(frame.instances.is_empty() && frame.runs.is_empty());
        for i in 0..1000 {
            entities.insert(i.to_string(), entity.clone());
        }
        frame.prepare(&entities);
        assert_eq!(frame.instances.len(), 1000);
        assert_eq!(frame.runs.len(), 1);
        assert_eq!(frame.runs[0].count, 1000);
    }

    #[test]
    fn instances_carry_the_observed_sheet_cell() {
        let scene = serde_json::from_value(serde_json::json!({"entities": [
            {"id":"plain", "sprite":{"asset":"a"}},
            {"id":"still", "sprite":{"asset":"a","layer":1,"sheet":{"columns":4,"rows":2},"frame":6}},
            {"id":"walk", "sprite":{"asset":"a","layer":2,"sheet":{"columns":4,"rows":2}},
             "sprite_animation":{"frames":[0,5],"fps":60}}
        ]}))
        .unwrap();
        let mut runtime = EngineRuntime::load_source(
            "sheet",
            "main.luau",
            "return {start=function(api) end,update=function(api,dt) end}",
            Some(scene),
        )
        .unwrap();
        let mut frame = Frame::default();
        frame.prepare(&runtime.observe().entities);
        let cells: Vec<_> = frame.instances.iter().map(|v| v[6..10].to_vec()).collect();
        assert_eq!(
            cells,
            [[0., 0., 1., 1.], [0.5, 0.5, 0.25, 0.5], [0., 0., 0.25, 0.5]]
        );
        frame.prepare(&runtime.tick().unwrap().entities);
        assert_eq!(frame.instances[2][6..10], [0.25, 0.5, 0.25, 0.5]);
        assert!(frame.instances.iter().all(|v| v[10] == 1.0), "opaque by default");
    }
    #[test]
    fn order_sorts_inside_a_layer_and_mirrored_or_faded_sprites_keep_positive_size() {
        let scene = serde_json::from_value(serde_json::json!({"entities":[
            {"id":"a", "transform":{"x":1,"y":0}, "sprite":{"asset":"t","layer":1,"order":5}},
            {"id":"b", "transform":{"x":2,"y":0}, "sprite":{"asset":"t","layer":1,"order":-2.5,"flip_x":true,"opacity":0.4}},
            {"id":"c", "transform":{"x":3,"y":0}, "sprite":{"asset":"t","layer":1}},
            {"id":"d", "transform":{"x":4,"y":0}, "sprite":{"asset":"t","layer":0,"order":99}},
            {"id":"e", "transform":{"x":5,"y":0}, "sprite":{"asset":"t","layer":1,"order":5,"sheet":{"columns":4,"rows":1},"frame":1,"flip_x":true}}
        ]})).unwrap();
        let runtime = EngineRuntime::load_source("order", "main.luau", "return {start=function()end,update=function()end}", Some(scene)).unwrap();
        let mut frame = Frame::default();
        frame.prepare(&runtime.observe().entities);
        let xs: Vec<f32> = frame.instances.iter().map(|v| v[0]).collect();
        assert_eq!(xs, [4., 2., 3., 1., 5.], "layer, then order, then id for equal orders");
        let b = frame.instances[1];
        assert_eq!((b[2], b[3], b[6], b[8], b[10]), (1., 1., 1., -1., 0.4), "mirrored: u from the right, positive size");
        let e = frame.instances[4];
        assert_eq!((e[6], e[8]), (0.5, -0.25), "a mirrored sheet cell samples right to left");
        let rejected = match serde_json::from_value(serde_json::json!({"entities":[{"id":"x","sprite":{"asset":"t","opacity":1.5}}]})) {
            Ok(scene) => EngineRuntime::load_source("bad", "main.luau", "return {start=function()end,update=function()end}", Some(scene)).is_err(),
            Err(_) => true,
        };
        assert!(rejected, "opacity outside 0..1 is rejected");
    }
    #[test]
    fn sprites_are_in_the_order_the_web_player_draws_them() {
        let shared: serde_json::Value = serde_json::from_str(include_str!("../../../tests/fixtures/picture-list.json")).unwrap();
        let sprites = shared["sprites"].as_array().unwrap();
        let entities = sprites.iter().enumerate().map(|(at, sprite)| serde_json::json!({"id": sprite[0], "transform": {"x": at, "y": 0},
            "sprite": {"asset": "t", "layer": sprite[1], "order": sprite[2]}}));
        let scene = serde_json::from_value(serde_json::json!({"entities": entities.rev().collect::<Vec<_>>()})).unwrap();
        let runtime = EngineRuntime::load_source("shared", "main.luau", "return {start=function()end,update=function()end}", Some(scene)).unwrap();
        let mut frame = Frame::default();
        frame.prepare(&runtime.observe().entities);
        assert!(frame.instances.iter().enumerate().all(|(at, instance)| instance[0] == at as f32) && frame.instances.len() == sprites.len());
    }
    #[test]
    fn one_prepared_snapshot_switches_texture_frame_transform_size_and_layer_together() {
        let scene=serde_json::from_value(serde_json::json!({"entities":[{"id":"actor","sprite":{"asset":"old"}}]})).unwrap();
        let runtime=EngineRuntime::load_source("appearance","main.luau",
            "return {start=function()end,update=function()end}",Some(scene)).unwrap();
        let mut entities=runtime.observe().entities;let mut frame=Frame::default();frame.prepare(&entities);
        assert_eq!(frame.runs[0].asset,"old");
        let actor=entities.get_mut("actor").unwrap();
        actor.sprite=Some(serde_json::from_value(serde_json::json!({"asset":"new","size":{"x":2,"y":3},
            "layer":7,"sheet":{"columns":4,"rows":2},"frame":6})).unwrap());
        actor.transform=unone_engine::Vec2 {x:5.,y:6.};actor.rotation=0.5;
        actor.scale=unone_engine::Vec2 {x:-2.,y:4.};
        frame.prepare_selected(&entities,|_|true);
        assert_eq!(frame.runs[0].asset,"new");
        assert_eq!(frame.instances[0],[5.,6.,-4.,12.,0.5,7.,0.5,0.5,0.25,0.5,1.]);
    }
}
