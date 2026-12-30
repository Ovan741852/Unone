//! Host-rendered UI: the tree a script publishes with `ui.setRoot`, parsed and
//! validated here so every host receives the same plain, checked nodes.
//!
//! - `tree`: the published tree and its construction from JSON;
//! - `capacity`: the contract's limits, budgets, rejections, and the guard
//!   that enforces them on the raw JSON before typed parsing;
//! - `raw`: the wire shape scripts write (serde and the generated schema);
//! - `parse` and `kinds`: raw nodes to `UiNode`s, shared key rules first, then
//!   one parser per kind;
//! - `placement`: the design space and how a node declares its rect;
//! - `node` and `usage`: the published node types and their inspection;
//! - `reuse`: a republish takes the subtrees an earlier one checked when it
//!   holds the same frozen tables, and parses only the rest;
//! - `style`, `slice`, `slider`, `scroll`, `follow`, `background`,
//!   `image_quad`, `image_batch` and `text_shadow`: what nodes carry, each
//!   with its own rules.
mod background;
mod capacity;
mod follow;
mod image_batch;
mod image_quad;
mod kinds;
mod node;
mod parse;
mod placement;
mod raw;
#[cfg(feature = "ui")]
mod reuse;
mod scroll;
mod slice;
mod slider;
mod style;
mod text_shadow;
mod tree;
mod usage;

pub use background::UiBackgroundScope;
pub use capacity::{UiBudget, UiPublishError, UiRejection, ui_contract};
pub use follow::UiFollow;
#[cfg(feature = "ui")]
pub(crate) use image_batch::Resources;
pub(crate) use image_batch::{MAX_ENCODED_REGISTRY_BYTES, MAX_ENCODED_RESOURCE_BYTES};
pub use image_batch::{UiImageBatchDefinition, UiImageBatchResource, UiImageTransform};
pub use image_quad::UiImageQuad;
pub use node::{UiImageFit, UiNode};
pub use placement::{UI_DESIGN_HEIGHT, UI_DESIGN_WIDTH, UI_REFERENCE_ASPECT, UiAnchor, UiRect};
#[cfg(feature = "dev-tools")]
pub(crate) use raw::RawUiTree;
#[cfg(feature = "ui")]
pub(crate) use reuse::{FreshNode, ReuseCounts, SourceNode, UiReuse, UiSource};
pub use scroll::UiScroll;
pub use slice::UiSlice;
pub use slider::{UiSliderAxis, UiSliderDrag};
pub use style::{UiInsets, UiStyle, UiTextAlign, UiTextOverflow, UiTextWrap, UiVerticalAlign};
pub use text_shadow::UiTextShadow;
pub use tree::UiTree;
pub use usage::UiUsage;

#[cfg(test)]
#[path = "ui_image_batch_tests.rs"]
mod image_batch_tests;

#[cfg(test)]
mod tests {
    use super::{UI_REFERENCE_ASPECT, UiBackgroundScope, UiNode, UiRect, UiTree};

    #[test]
    fn slider_drag_geometry_defaults_and_raw_boundary_validation() {
        let slider = serde_json::json!({"kind":"slider","id":"volume","text":"50%","action":"Volume",
            "rect":{"x":10,"y":10,"width":30,"height":10},
            "drag":{"track_rect":{"x":12,"y":12,"width":26,"height":2},"hit_rect":{"x":8,"y":8,"width":34,"height":14}}});
        let tree = |node| serde_json::json!({"kind":"screen","id":"screen","node":"screen","children":[node]});
        let json = serde_json::to_value(UiTree::from_json(tree(slider.clone())).unwrap()).unwrap();
        assert_eq!(json["children"][0]["drag"]["axis"], "horizontal");
        assert_eq!(json["children"][0]["drag"]["reverse"], false);
        assert_eq!(json["children"][0]["drag"]["enabled"], true);
        let mut old = slider.clone();
        old.as_object_mut().unwrap().remove("drag");
        assert!(serde_json::to_value(UiTree::from_json(tree(old)).unwrap()).unwrap()["children"][0].get("drag").is_none());
        for (field, invalid) in [
            ("axis", serde_json::json!("diagonal")),
            ("reverse", serde_json::json!(1)),
            ("enabled", serde_json::json!("true")),
            ("unknown", serde_json::json!(true)),
        ] {
            let mut node = slider.clone();
            node["drag"][field] = invalid;
            assert!(UiTree::from_json(tree(node)).is_err(), "{field}");
        }
        for (field, invalid) in [("x", -1.0), ("y", -1.0), ("width", 0.0), ("height", -1.0), ("x", 90.0)] {
            let mut node = slider.clone();
            node["drag"]["track_rect"][field] = invalid.into();
            assert!(UiTree::from_json(tree(node)).unwrap_err().contains("UI_SLIDER_DRAG_INVALID"));
        }
        let mut node = slider.clone();
        node["kind"] = "button".into();
        assert!(UiTree::from_json(tree(node)).unwrap_err().contains("UI_SLIDER_DRAG_KIND"));
        let mut node = slider.clone();
        node.as_object_mut().unwrap().remove("rect");
        node["anchor"] = "center".into();
        node["size"] = serde_json::json!({"width":30,"height":10});
        assert!(UiTree::from_json(tree(node)).is_ok());
        let mut local = slider;
        local["drag"]["track_rect"]["y"] = 1000.into();
        let local_tree = |node| {
            tree(
                serde_json::json!({"kind":"scroll_view","id":"list","viewport":{"left":10,"top":10,"width":50,"height":50},"scroll":{},"children":[node]}),
            )
        };
        assert!(UiTree::from_json(local_tree(local.clone())).is_ok());
        local["drag"]["hit_rect"]["x"] = (-1).into();
        assert!(UiTree::from_json(local_tree(local.clone())).is_ok(), "hit tolerance is clipped by the host");
        local["drag"]["track_rect"]["x"] = (-1).into();
        assert!(UiTree::from_json(local_tree(local)).unwrap_err().contains("UI_SLIDER_DRAG_INVALID"));
    }

    #[test]
    fn scroll_momentum_defaults_and_raw_boundary_validation() {
        let node = serde_json::json!({"kind":"scroll_view","id":"scroller",
            "viewport":{"left":10,"top":10,"width":20,"height":20},"scroll":{}});
        let value = serde_json::json!({"kind":"screen","id":"s","node":"s","children":[node]});
        let json = serde_json::to_value(UiTree::from_json(value.clone()).unwrap()).unwrap();
        assert_eq!(json["children"][0]["scroll"]["inertia"], false);
        assert_eq!(json["children"][0]["scroll"]["deceleration"], 8.0);
        let mut value = value;
        value["children"][0]["scroll"]["inertia"] = true.into();
        value["children"][0]["scroll"]["deceleration"] = 12.0.into();
        assert!(UiTree::from_json(value.clone()).is_ok());
        for invalid in [serde_json::json!(0), serde_json::json!(-1), serde_json::json!(101), serde_json::json!("8")] {
            value["children"][0]["scroll"]["deceleration"] = invalid;
            assert!(UiTree::from_json(value.clone()).is_err());
        }
        value["children"][0]["scroll"]["deceleration"] = 8.into();
        value["children"][0]["scroll"]["inertia"] = "yes".into();
        assert!(UiTree::from_json(value).is_err());
    }

    fn background_panel(scope: serde_json::Value) -> serde_json::Value {
        serde_json::json!({"kind":"panel","id":"surface",
            "rect":{"x":12,"y":12,"width":16,"height":16},"background_for":scope})
    }

    fn background_component(children: Vec<serde_json::Value>) -> serde_json::Value {
        serde_json::json!({"kind":"component","id":"card","component":"test.card",
            "rect":{"x":10,"y":10,"width":20,"height":20},"children":children})
    }

    fn background_screen(children: Vec<serde_json::Value>) -> serde_json::Value {
        serde_json::json!({"kind":"screen","id":"screen","node":"settings","children":children})
    }

    #[test]
    fn background_ownership_roundtrips_without_changing_order_or_placement() {
        let mut image = background_panel(serde_json::json!({"component":"card"}));
        image["kind"] = "image".into();
        image["asset"] = "asset://card".into();
        let mut value = background_screen(vec![
            background_panel(serde_json::json!({"screen":true})),
            background_component(vec![image]),
            serde_json::json!({"kind":"panel","id":"plain","rect":{"x":0,"y":0,"width":1,"height":1}}),
        ]);
        value["children"][0]["id"] = "backdrop".into();
        // Root and component ids have always been separate namespaces. Explicit
        // scope objects preserve the distinction even when their ids match.
        value["id"] = "card".into();
        let tree = UiTree::from_json(value).unwrap();
        assert_eq!(tree.children[0].background_for(), Some(&UiBackgroundScope::Screen { screen: true }));
        assert_eq!(tree.children[1].children()[0].background_for(), Some(&UiBackgroundScope::Component { component: "card".into() }));
        assert!(tree.children[2].background_for().is_none());
        let serialized = serde_json::to_value(&tree).unwrap();
        assert_eq!(serialized["children"][0]["id"], "backdrop");
        assert_eq!(serialized["children"][0]["background_for"], serde_json::json!({"screen":true}));
        assert_eq!(serialized["children"][1]["children"][0]["background_for"], serde_json::json!({"component":"card"}));
        assert_eq!(*tree.children[1].children()[0].rect(), UiRect { x: 12.0, y: 12.0, width: 16.0, height: 16.0 });
        assert!(serialized["children"][2].get("background_for").is_none());
        assert!(serde_json::to_value(UiBackgroundScope::Screen { screen: false }).is_err());
    }

    #[test]
    fn background_ownership_rejects_ambiguous_scopes_and_inapplicable_nodes() {
        for scope in [
            serde_json::json!({"screen":false}),
            serde_json::json!({"screen":true,"component":"card"}),
            serde_json::json!({"screen":true,"extra":true}),
            serde_json::json!({"component":"card","extra":true}),
            serde_json::json!({}),
            serde_json::json!("screen"),
            serde_json::json!({"screen":"true"}),
        ] {
            assert!(UiTree::from_json(background_screen(vec![background_panel(scope.clone())])).is_err(), "accepted {scope}");
        }
        for kind in ["text", "button", "slider", "combobox", "component", "scroll_view"] {
            let mut node = background_panel(serde_json::json!({"screen":true}));
            node["kind"] = kind.into();
            let error = UiTree::from_json(background_screen(vec![node])).unwrap_err();
            assert!(error.contains("UI_BACKGROUND_KIND"), "{kind}: {error}");
        }
        let mut root = background_screen(vec![background_panel(serde_json::json!({"screen":true}))]);
        root["background_for"] = serde_json::json!({"screen":true});
        assert!(UiTree::from_json(root).unwrap_err().contains("unknown field `background_for`"));
    }

    #[test]
    fn a_screen_without_children_is_refused_by_name() {
        // `{}` is what an empty Luau table converts to.
        for children in [serde_json::json!([]), serde_json::json!({})] {
            let error =
                UiTree::from_json(serde_json::json!({"kind":"screen","id":"blank","node":"blank","children":children})).unwrap_err();
            assert!(error.starts_with("UI_SCREEN_EMPTY") && error.contains("'blank'"), "{error}");
        }
    }

    #[test]
    fn background_component_scope_requires_an_actual_ancestor() {
        for target in ["", "missing", "screen", "surface", "sibling", "descendant"] {
            let mut card = background_component(vec![background_panel(serde_json::json!({"component":target}))]);
            card["children"].as_array_mut().unwrap().push(serde_json::json!({
                "kind":"component","id":"descendant","component":"test.child",
                "rect":{"x":12,"y":12,"width":1,"height":1},"children":[]}));
            let sibling = serde_json::json!({"kind":"component","id":"sibling","component":"test.sibling",
                "rect":{"x":10,"y":10,"width":20,"height":20},"children":[]});
            let error = UiTree::from_json(background_screen(vec![sibling, card])).unwrap_err();
            assert!(error.contains("UI_BACKGROUND_SCOPE") && error.contains("ancestor"), "{target}: {error}");
        }
        let error = UiTree::from_json(background_screen(vec![background_panel(serde_json::json!({"component":"screen"}))])).unwrap_err();
        assert!(error.contains("UI_BACKGROUND_SCOPE"));
        // A non-immediate ancestor is valid without making nested coordinates local.
        let nested = serde_json::json!({"kind":"component","id":"inner","component":"test.inner",
            "rect":{"x":12,"y":12,"width":16,"height":16},
            "children":[background_panel(serde_json::json!({"component":"card"}))]});
        assert!(UiTree::from_json(background_screen(vec![background_component(vec![nested])])).is_ok());
    }

    #[test]
    fn background_ownership_cannot_cross_scroll_coordinate_boundaries() {
        let scroll = |children: Vec<serde_json::Value>| {
            serde_json::json!({"kind":"scroll_view","id":"scroller",
            "viewport":{"left":10,"top":10,"width":30,"height":30},"scroll":{},"children":children})
        };
        for scope in [serde_json::json!({"screen":true}), serde_json::json!({"component":"card"})] {
            let value = background_screen(vec![background_component(vec![scroll(vec![background_panel(scope)])])]);
            assert!(UiTree::from_json(value).unwrap_err().contains("UI_BACKGROUND_SCOPE"));
        }
        // A component inside local content may own a local decorative surface.
        let local = scroll(vec![background_component(vec![background_panel(serde_json::json!({"component":"card"}))])]);
        assert!(UiTree::from_json(background_screen(vec![local])).is_ok());
        let mut nested = scroll(vec![background_panel(serde_json::json!({"component":"card"}))]);
        nested["id"] = "nested_scroller".into();
        let local = scroll(vec![background_component(vec![nested])]);
        assert!(UiTree::from_json(background_screen(vec![local])).unwrap_err().contains("UI_BACKGROUND_SCOPE"));
    }

    #[test]
    fn background_surface_must_fit_scope_without_changing_the_authored_rect() {
        for rect in [
            serde_json::json!({"x":9,"y":12,"width":16,"height":16}),
            serde_json::json!({"x":12,"y":9,"width":16,"height":16}),
            serde_json::json!({"x":12,"y":12,"width":19,"height":16}),
            serde_json::json!({"x":12,"y":12,"width":16,"height":19}),
        ] {
            let mut panel = background_panel(serde_json::json!({"component":"card"}));
            panel["rect"] = rect;
            let error = UiTree::from_json(background_screen(vec![background_component(vec![panel])])).unwrap_err();
            assert!(error.contains("UI_BACKGROUND_BOUNDS"), "{error}");
        }
        let mut panel = background_panel(serde_json::json!({"component":"card"}));
        panel["rect"] = serde_json::json!({"x":10.0-1e-9,"y":10.0,"width":20.0+2e-9,"height":20.0});
        let tree = UiTree::from_json(background_screen(vec![background_component(vec![panel.clone()])])).unwrap();
        assert_eq!(serde_json::to_value(tree).unwrap()["children"][0]["children"][0]["rect"], panel["rect"]);
    }

    #[test]
    fn background_component_reference_counts_toward_the_string_budget() {
        let target = "x".repeat(super::ui_contract().max_string_bytes + 1);
        let error = UiTree::from_json(background_screen(vec![background_panel(serde_json::json!({"component":target}))])).unwrap_err();
        assert!(error.contains("UI_STRING_LIMIT"), "{error}");
    }

    #[cfg(feature = "dev-tools")]
    #[test]
    fn background_scope_schema_matches_exact_runtime_objects() {
        let schema = serde_json::to_value(schemars::schema_for!(UiBackgroundScope)).unwrap();
        let variants = schema["anyOf"].as_array().unwrap();
        assert_eq!(variants.len(), 2);
        for variant in variants {
            assert_eq!(variant["additionalProperties"], false);
        }
        assert_eq!(variants[0]["properties"]["screen"]["const"], true);
    }

    #[test]
    fn configurable_budget_counts_wrappers_and_preserves_large_screens() {
        let node = |i| serde_json::json!({"kind":"text","id":format!("t{i}"),"text":"x","rect":{"x":0,"y":0,"width":1,"height":1}});
        let mut value = serde_json::json!({"kind":"screen","id":"s","node":"test","children":(0..3000).map(node).collect::<Vec<_>>()});
        let error = UiTree::from_json(value.clone()).unwrap_err();
        assert!(error.contains("UI_NODE_LIMIT") && error.contains("children[2048]") && error.contains("used=2049"), "{error}");
        value["budget"] = serde_json::json!({"max_nodes":3000});
        let tree = UiTree::from_json(value.clone()).unwrap();
        assert_eq!(tree.usage().logical_nodes, 3000);
        assert_eq!(tree.usage().limit_source, "screen.budget");
        assert_eq!(serde_json::to_value(tree).unwrap()["budget"]["max_nodes"], 3000);
        for bad in [0, 16385] {
            value["budget"]["max_nodes"] = bad.into();
            assert!(UiTree::from_json(value.clone()).unwrap_err().contains("UI_BUDGET_INVALID"));
        }
        value["children"] = serde_json::json!([{"kind":"component","id":"group","component":"panel","rect":{"x":0,"y":0,"width":1,"height":1},"children":[node(0)]}]);
        value["budget"]["max_nodes"] = 1.into();
        assert!(UiTree::from_json(value).unwrap_err().contains("children[0].children[0]"));
    }

    #[test]
    fn slice_is_one_node_and_nine_regions_with_safe_small_destinations() {
        let mut value = serde_json::json!({"kind":"screen","id":"s","node":"test","children":[{"kind":"image","id":"panel","asset":"texture://panel","rect":{"x":0,"y":0,"width":100,"height":100},"slice":{"left":2,"top":3,"right":4,"bottom":5,"pixels_per_unit":2}}]});
        let tree = UiTree::from_json(value.clone()).unwrap();
        assert_eq!(tree.usage().logical_nodes, 1);
        assert_eq!(tree.usage().render_regions_upper_bound, 9);
        let UiNode::Image { slice: Some(slice), .. } = tree.children[0] else { panic!() };
        let patches = slice.patches(20.0, 20.0, 200.0, 100.0, 100.0).unwrap();
        assert_eq!(patches.len(), 9);
        assert_eq!(patches[0].1.width, 1.0);
        assert_eq!(patches[0].1.height, 1.5);
        let small = slice.patches(20.0, 20.0, 1.0, 1.0, 100.0).unwrap();
        for (_, d) in small {
            assert!(d.x + d.width <= 1.0 + 1e-9 && d.y + d.height <= 1.0 + 1e-9);
        }
        assert!(slice.patches(4.0, 4.0, 100.0, 100.0, 100.0).unwrap_err().contains("UI_SLICE_BOUNDS"));
        value["children"][0]["slice"]["pixels_per_unit"] = 0.into();
        assert!(UiTree::from_json(value.clone()).unwrap_err().contains("UI_SLICE_INVALID"));
        value["children"][0]["slice"]["pixels_per_unit"] = 2.into();
        value["children"][0]["fit"] = "cover".into();
        assert!(UiTree::from_json(value).unwrap_err().contains("UI_SLICE_FIT_CONFLICT"));
    }

    #[test]
    fn combobox_preserves_controlled_state_and_requires_action() {
        let mut value = serde_json::json!({
            "kind":"screen", "id":"settings", "node":"settings", "children":[{
                "kind":"combobox", "id":"quality", "text":"High", "action":"QualityToggle",
                "rect":{"x":10,"y":10,"width":70,"height":10}
            }]
        });
        let tree = UiTree::from_json(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(tree).unwrap()["children"][0]["expanded"], false);
        value["children"][0]["expanded"] = true.into();
        let tree = UiTree::from_json(value.clone()).unwrap();
        let serialized = serde_json::to_value(tree).unwrap();
        assert_eq!(serialized["children"][0]["expanded"], true);
        assert_eq!(serialized["children"][0]["action"], "QualityToggle");
        value["children"][0]["action"] = "".into();
        assert!(UiTree::from_json(value.clone()).is_err());
        value["children"][0]["kind"] = "text".into();
        assert!(UiTree::from_json(value).unwrap_err().contains("expanded on combobox"));
    }

    #[test]
    fn validates_and_serializes_the_minimal_flat_tree() {
        let tree = UiTree::from_json(serde_json::json!({
            "kind": "screen",
            "id": "dialogue",
            "node": "intro",
            "children": [
                {
                    "kind": "text",
                    "id": "speaker",
                    "rect": {"x": 10.0, "y": 70.0, "width": 80.0, "height": 10.0},
                    "text": "Mira"
                },
                {
                    "kind": "button",
                    "id": "kind",
                    "rect": {"x": 10.0, "y": 10.0, "width": 35.0, "height": 10.0},
                    "text": "Kind",
                    "action": "ChooseKind"
                }
            ]
        }))
        .unwrap();

        assert_eq!(
            serde_json::to_value(tree).unwrap(),
            serde_json::json!({
                "kind": "screen",
                "id": "dialogue",
                "node": "intro",
                "children": [
                    {
                        "kind": "text",
                        "id": "speaker",
                        "rect": {"x": 10.0, "y": 70.0, "width": 80.0, "height": 10.0},
                        "text": "Mira"
                    },
                    {
                        "kind": "button",
                        "id": "kind",
                        "rect": {"x": 10.0, "y": 10.0, "width": 35.0, "height": 10.0},
                        "text": "Kind",
                        "action": "ChooseKind"
                    }
                ]
            })
        );
    }

    fn follow_tree(label: serde_json::Value) -> Result<UiTree, String> {
        UiTree::from_json_for_viewport(serde_json::json!({"kind": "screen", "id": "s", "node": "s", "children": [label]}), 16.0 / 9.0)
    }

    #[test]
    fn a_following_component_is_authored_at_the_centre_and_moved_by_its_projected_point() {
        let label = serde_json::json!({"kind": "component", "id": "tag", "component": "name",
        "follow": {"entity": "npc", "y": -1.0}, "rect": {"x": 47.0, "y": 48.0, "width": 6.0, "height": 2.0},
        "children": [
            {"kind": "panel", "id": "tag-paper", "rect": {"x": 47.0, "y": 48.0, "width": 6.0, "height": 2.0}},
            {"kind": "text", "id": "tag-text", "text": "Hu", "rect": {"x": 47.0, "y": 48.0, "width": 6.0, "height": 2.0}},
        ]});
        let tree = follow_tree(label.clone()).unwrap();
        assert!(tree.has_follow());
        let json = serde_json::to_value(&tree).unwrap();
        assert_eq!(json["children"][0]["follow"], serde_json::json!({"entity": "npc", "x": 0.0, "y": -1.0}));
        let moved = tree.resolve_follow(|follow| (follow.entity == "npc").then_some((60.0, 45.0)));
        assert_eq!(*moved.children[0].rect(), UiRect { x: 57.0, y: 43.0, width: 6.0, height: 2.0 });
        let UiNode::Component { children, .. } = &moved.children[0] else { panic!() };
        assert_eq!(*children[1].rect(), UiRect { x: 57.0, y: 43.0, width: 6.0, height: 2.0 });
        assert!(tree.resolve_follow(|_| None).children.is_empty(), "a missing entity hides the component");
        assert_eq!(*tree.children[0].rect(), UiRect { x: 47.0, y: 48.0, width: 6.0, height: 2.0 }, "the published tree is unchanged");
        // Only a component follows; nothing interactive, no nesting, a real entity id.
        let text = serde_json::json!({"kind": "text", "id": "t", "text": "x", "follow": {"entity": "npc"}, "rect": {"x": 1.0, "y": 1.0, "width": 2.0, "height": 2.0}});
        assert!(follow_tree(text).unwrap_err().contains("UI_FOLLOW_KIND"));
        let mut button = label.clone();
        button["children"][1] = serde_json::json!({"kind": "button", "id": "b", "text": "x", "action": "A", "rect": {"x": 47.0, "y": 48.0, "width": 6.0, "height": 2.0}});
        assert!(follow_tree(button).unwrap_err().contains("UI_FOLLOW_INTERACTIVE"));
        let mut nested = label.clone();
        nested["children"][1] = serde_json::json!({"kind": "component", "id": "n", "component": "n", "follow": {"entity": "other"}, "rect": {"x": 47.0, "y": 48.0, "width": 6.0, "height": 2.0}});
        assert!(follow_tree(nested).unwrap_err().contains("UI_FOLLOW_NESTED"));
        let mut empty = label;
        empty["follow"]["entity"] = serde_json::json!("");
        assert!(follow_tree(empty).unwrap_err().contains("UI_FOLLOW_ENTITY"));
    }

    fn anchored(node: serde_json::Value, aspect: f64) -> UiRect {
        let tree =
            UiTree::from_json_for_viewport(serde_json::json!({"kind": "screen", "id": "s", "node": "s", "children": [node]}), aspect)
                .unwrap();
        *tree.children[0].rect()
    }

    fn corner_button() -> serde_json::Value {
        serde_json::json!({
            "kind": "button", "id": "spin", "text": "Spin", "action": "Spin",
            "anchor": "bottom_right",
            "offset": {"x": 4.0, "y": 4.0},
            "size": {"width": 30.0, "height": 10.0}
        })
    }

    /// The point of anchoring: one declaration stays in the same corner and
    /// keeps its shape when the screen changes shape.
    #[test]
    fn an_anchored_node_keeps_its_corner_and_proportions_on_any_aspect() {
        let wide = anchored(corner_button(), UI_REFERENCE_ASPECT);
        let tall = anchored(corner_button(), 9.0 / 16.0);

        assert!((wide.y - 4.0).abs() < 1e-9, "{wide:?}");
        assert!((tall.y - 4.0).abs() < 1e-9, "{tall:?}");
        let wide_gap = (100.0 - (wide.x + wide.width)) * UI_REFERENCE_ASPECT;
        let tall_gap = (100.0 - (tall.x + tall.width)) * (9.0 / 16.0);
        assert!((wide_gap - 4.0).abs() < 1e-9, "{wide_gap}");
        assert!((tall_gap - 4.0).abs() < 1e-9, "{tall_gap}");

        assert!((wide.width * UI_REFERENCE_ASPECT / wide.height - 3.0).abs() < 1e-9);
        assert!((tall.width * (9.0 / 16.0) / tall.height - 3.0).abs() < 1e-9);
        assert!(tall.width > wide.width, "a narrow screen needs more design width for the same shape");
    }

    #[test]
    fn a_centered_node_is_centered() {
        let rect = anchored(
            serde_json::json!({
                "kind": "text", "id": "title", "text": "Title",
                "anchor": "center", "size": {"width": 40.0, "height": 10.0}
            }),
            UI_REFERENCE_ASPECT,
        );
        assert!((rect.x + rect.width / 2.0 - 50.0).abs() < 1e-9, "{rect:?}");
        assert!((rect.y + rect.height / 2.0 - 50.0).abs() < 1e-9, "{rect:?}");
    }

    #[test]
    fn placement_must_be_declared_exactly_once() {
        let both = UiTree::from_json(serde_json::json!({
            "kind": "screen", "id": "s", "node": "s", "children": [{
                "kind": "text", "id": "t", "text": "x",
                "rect": {"x": 0.0, "y": 0.0, "width": 10.0, "height": 10.0},
                "anchor": "center", "size": {"width": 10.0, "height": 10.0}
            }]
        }));
        assert!(both.unwrap_err().contains("pick one placement"));

        let neither = UiTree::from_json(serde_json::json!({
            "kind": "screen", "id": "s", "node": "s", "children": [
                {"kind": "text", "id": "t", "text": "x"}
            ]
        }));
        assert!(neither.unwrap_err().contains("either a rect or an anchor"));

        let sizeless = UiTree::from_json(serde_json::json!({
            "kind": "screen", "id": "s", "node": "s", "children": [
                {"kind": "text", "id": "t", "text": "x", "anchor": "top"}
            ]
        }));
        assert!(sizeless.unwrap_err().contains("requires a size"));
    }

    #[test]
    fn rejects_duplicate_ids_and_invalid_rectangles() {
        let duplicate = UiTree::from_json(serde_json::json!({
            "kind": "screen", "id": "screen", "node": "intro",
            "children": [
                {"kind": "text", "id": "same", "rect": {"x": 0, "y": 0, "width": 1, "height": 1}, "text": "a"},
                {"kind": "text", "id": "same", "rect": {"x": 0, "y": 0, "width": 1, "height": 1}, "text": "b"}
            ]
        }))
        .unwrap_err();
        assert!(duplicate.contains("duplicated"));

        let invalid_rect = UiTree::from_json(serde_json::json!({
            "kind": "screen", "id": "screen", "node": "intro",
            "children": [{"kind": "text", "id": "text", "rect": {"x": 0, "y": 0, "width": 0, "height": 1}, "text": "a"}]
        }))
        .unwrap_err();
        assert!(invalid_rect.contains("greater than zero"));

        let outside_design_space = UiTree::from_json(serde_json::json!({
            "kind": "screen",
            "id": "screen",
            "node": "main",
            "children": [{"kind": "text", "id": "text", "rect": {"x": 960, "y": 0, "width": 10, "height": 1}, "text": "bad"}]
        }))
        .unwrap_err();
        assert!(outside_design_space.contains("normalized 0..100"));
    }

    #[test]
    fn parts_may_slide_over_the_edge_of_the_stage() {
        let part = |x: f64, y: f64, width: f64| {
            UiTree::from_json(serde_json::json!({
                "kind": "screen", "id": "screen", "node": "main",
                "children": [{"kind": "text", "id": "text", "rect": {"x": x, "y": y, "width": width, "height": 10}, "text": "a"}]
            }))
        };
        // Half out, wholly out, larger than the stage: a panel on its way in.
        for (x, y, width) in [(-14.0, 0.0, 28.0), (-28.0, 0.0, 28.0), (100.0, 95.0, 20.0), (-10.0, -10.0, 120.0)] {
            assert!(part(x, y, width).is_ok(), "{x} {y} {width}");
        }
        for (x, y, width) in [(-101.0, 0.0, 10.0), (195.0, 0.0, 10.0), (0.0, 191.0, 10.0), (0.0, 0.0, f64::INFINITY)] {
            assert!(part(x, y, width).is_err(), "{x} {y} {width}");
        }
    }

    #[test]
    fn rejects_images_without_a_stable_id() {
        let invalid_asset = UiTree::from_json(serde_json::json!({
            "kind": "screen",
            "id": "screen",
            "node": "main",
            "children": [{"kind": "image", "id": "logo", "asset": "assets/logo.svg", "rect": {"x": 0, "y": 0, "width": 1, "height": 1}}]
        }))
        .unwrap_err();
        assert!(invalid_asset.contains("stable id"));
    }

    #[test]
    fn validates_images_and_nested_reusable_components() {
        let tree = UiTree::from_json(serde_json::json!({
            "kind": "screen",
            "id": "screen",
            "node": "screen",
            "children": [{
                "kind": "component",
                "id": "toolbar",
                "component": "ui.toolbar",
                "rect": {"x": 0, "y": 80, "width": 100, "height": 20},
                "children": [
                    {"kind": "image", "id": "logo", "asset": "asset://ui/logo", "fit": "contain", "alt": "Unone", "rect": {"x": 5, "y": 85, "width": 10, "height": 10}},
                    {"kind": "button", "id": "save", "text": "Save", "action": "Save", "rect": {"x": 20, "y": 85, "width": 20, "height": 10}},
                    {"kind": "slider", "id": "volume", "text": "80%", "action": "Setting_music", "rect": {"x": 45, "y": 85, "width": 30, "height": 10}}
                ]
            }]
        }))
        .unwrap();
        assert!(matches!(tree.children[0], UiNode::Component { .. }));
        assert_eq!(tree.children[0].id(), "toolbar");
        assert_eq!(tree.children[0].children().len(), 3);
        assert_eq!(serde_json::to_value(tree.children[0].children()[0].clone()).unwrap()["kind"], "image");
        assert_eq!(serde_json::to_value(tree.children[0].children()[0].clone()).unwrap()["alt"], "Unone");
        assert_eq!(serde_json::to_value(tree.children[0].children()[2].clone()).unwrap()["kind"], "slider");
    }

    #[test]
    fn rejects_duplicate_ids_across_nested_components_and_limits_depth() {
        let duplicate = UiTree::from_json(serde_json::json!({
            "kind": "screen", "id": "screen", "node": "screen", "children": [{
                "kind": "component", "id": "group", "component": "ui.group", "rect": {"x": 0, "y": 0, "width": 100, "height": 100},
                "children": [{"kind": "text", "id": "same", "text": "a", "rect": {"x": 0, "y": 0, "width": 10, "height": 10}}]
            }, {"kind": "text", "id": "same", "text": "b", "rect": {"x": 20, "y": 0, "width": 10, "height": 10}}]
        }))
        .unwrap_err();
        assert!(duplicate.contains("duplicated"));

        let mut node = serde_json::json!({"kind": "text", "id": "leaf", "text": "x", "rect": {"x": 0, "y": 0, "width": 1, "height": 1}});
        for index in (0..17).rev() {
            node = serde_json::json!({"kind": "component", "id": format!("group{index}"), "component": "ui.group", "rect": {"x": 0, "y": 0, "width": 100, "height": 100}, "children": [node]});
        }
        let depth_error =
            UiTree::from_json(serde_json::json!({"kind":"screen","id":"screen","node":"screen","children":[node]})).unwrap_err();
        assert!(depth_error.contains("maximum component nesting depth"));

        let mut within_limit =
            serde_json::json!({"kind": "text", "id": "leaf_ok", "text": "x", "rect": {"x": 0, "y": 0, "width": 1, "height": 1}});
        for index in (0..16).rev() {
            within_limit = serde_json::json!({"kind": "component", "id": format!("ok{index}"), "component": "ui.group", "rect": {"x": 0, "y": 0, "width": 100, "height": 100}, "children": [within_limit]});
        }
        assert!(UiTree::from_json(serde_json::json!({"kind":"screen","id":"screen_ok","node":"screen","children":[within_limit]})).is_ok());
    }

    #[test]
    fn node_types_have_stable_typed_shape() {
        let _ = UiNode::Text {
            id: "text".to_string(),
            rect: UiRect { x: 0.0, y: 0.0, width: 1.0, height: 1.0 },
            text: "hello".to_string(),
            style: None,
        };
    }
}
