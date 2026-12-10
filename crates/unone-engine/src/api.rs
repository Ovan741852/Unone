use std::path::Path;

use serde::Serialize;

use crate::diagnostics::{ActionSuggestion, Diagnostic, EngineResult};
use crate::{project::ProjectPaths, systems::SystemSettings};

mod descriptors;
mod search;
use descriptors::descriptors;
pub use search::search;

#[derive(Debug, Clone, Serialize)]
pub struct ApiParameter {
    pub name: String,
    pub type_name: String,
    pub meaning: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApiDescriptor {
    pub name: String,
    pub category: String,
    pub purpose: String,
    pub when_to_use: String,
    pub when_not_to_use: String,
    pub parameters: Vec<ApiParameter>,
    pub returns: String,
    pub side_effects: Vec<String>,
    pub frame_semantics: String,
    pub common_errors: Vec<String>,
    pub example: String,
    pub related_apis: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApiSearchReport {
    pub query: String,
    pub matches: Vec<ApiDescriptor>,
    pub suggested_next_actions: Vec<ApiSearchAction>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApiSearchAction {
    pub action: String,
    pub ready: bool,
    pub executable: Option<String>,
    pub argv: Option<Vec<String>>,
    pub reason: String,
    pub diagnostic: Option<Diagnostic>,
}

/// The canonical Luau type contract for the engine API.
///
/// `project init` inlines this into a new entry script and `game api typings`
/// writes it into an existing project. A test asserts it covers every API in
/// the index below, so a new capability cannot ship without its type.
pub fn typings() -> &'static str {
    include_str!("engine.d.luau")
}

/// Search the public engine API and attach the shared no-match guidance.
///
/// An empty query is intentionally a complete index request. A non-empty
/// query with no matches is still a successful search: gameplay verbs may be
/// game-owned composition rather than a missing engine primitive.
pub fn api_search_result(
    project_root: impl AsRef<Path>,
    query: &str,
) -> EngineResult<ApiSearchReport> {
    let matches = search(query);
    let mut result = EngineResult::success(ApiSearchReport {
        query: query.to_string(),
        matches,
        suggested_next_actions: Vec::new(),
    });

    if !query.trim().is_empty()
        && result
            .value
            .as_ref()
            .is_some_and(|report| report.matches.is_empty())
    {
        let mut diagnostic = Diagnostic::warning(
            "API_SEARCH_EMPTY",
            "No matching Engine API found",
            "This search did not match a public Engine API; the gameplay verb may be game-owned composition, so no match does not prove the engine lacks the capability. Inspect the complete API index and systems first, then decide whether a new engine capability is actually needed.",
        );
        diagnostic.facts = serde_json::json!({
            "search_scope": "public_engine_api",
            "query": query,
            "match_count": 0,
        });
        diagnostic.suggested_actions = vec![
            ActionSuggestion {
                action: "search_api_index".to_string(),
                description: "Use the structured executable/argv for action=search_api_index in value.suggested_next_actions to list the complete Engine API index."
                    .to_string(),
                command: None,
            },
            ActionSuggestion {
                action: "list_systems".to_string(),
                description: "Use the structured executable/argv for action=list_systems in value.suggested_next_actions; it is bound to this caller project and remains not ready if the project is unavailable."
                    .to_string(),
                command: None,
            },
        ];
        if let Some(report) = result.value.as_mut() {
            report.suggested_next_actions = suggested_next_actions(project_root.as_ref());
        }
        result.diagnostics.push(diagnostic);
    }

    result
}

fn suggested_next_actions(project_root: &Path) -> Vec<ApiSearchAction> {
    let full_index = ApiSearchAction {
        action: "search_api_index".to_string(),
        ready: true,
        executable: Some("game".to_string()),
        argv: Some(vec![
            "api".to_string(),
            "search".to_string(),
            String::new(),
            "--json".to_string(),
        ]),
        reason:
            "Query the complete public Engine API index; this query does not need project context."
                .to_string(),
        diagnostic: None,
    };

    let systems = match ProjectPaths::discover(project_root) {
        Ok((config, paths)) => match SystemSettings::from_config(&config) {
            Ok(_) => {
                let canonical_project = paths.root.to_string_lossy().into_owned();
                ApiSearchAction {
                    action: "list_systems".to_string(),
                    ready: true,
                    executable: Some("game".to_string()),
                    argv: Some(vec![
                        "--project".to_string(),
                        canonical_project,
                        "--json".to_string(),
                        "systems".to_string(),
                        "list".to_string(),
                    ]),
                    reason: "List the systems actually enabled for this caller project; argv is bound to the canonical project root."
                        .to_string(),
                    diagnostic: None,
                }
            }
            Err(diagnostic) => blocked_systems_action(*diagnostic),
        },
        Err(diagnostic) => blocked_systems_action(*diagnostic),
    };

    vec![full_index, systems]
}

fn blocked_systems_action(diagnostic: Diagnostic) -> ApiSearchAction {
    ApiSearchAction {
        action: "list_systems".to_string(),
        ready: false,
        executable: None,
        argv: None,
        reason: diagnostic.explanation.clone(),
        diagnostic: Some(diagnostic),
    }
}

pub fn describe(name: &str) -> Option<ApiDescriptor> {
    descriptors()
        .into_iter()
        .find(|descriptor| descriptor.name.eq_ignore_ascii_case(name.trim()))
}


#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{api_search_result, describe, descriptors, search, typings};

    #[test]
    fn image_preloads_search_describes_each_shared_binding() {
        for method in ["preload", "load", "unload", "retry", "status", "owners", "setOwner", "releaseOwner"] {
            let name = format!("assets.imagePreloads.{method}");
            let found = search(&name);
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].name, name);
            assert!(found[0].example.contains(&name));
        }
        assert!(search("streamable texture").iter().any(|api| api.name == "assets.imagePreloads.preload"));
    }

    #[test]
    fn generic_batch_collision_search_discovers_spatial_contract_and_bundled_guide() {
        for query in ["batch collision", "GPU collision", "空間查詢", "批次碰撞查詢"] {
            let found = search(query);
            assert!(!found.is_empty(), "{query}");
            assert!(found.iter().all(|api| api.name.starts_with("spatial.")), "{query}");
            assert!(found.iter().all(|api| api.when_to_use.contains("docs/spatial-batches.md")), "{query}");
            assert!(search(&format!("{query} unfindable")).is_empty(), "{query}");
        }
        assert_eq!(search("spatial.take")[0].name, "spatial.take");
    }

    #[test]
    fn typography_and_box_intents_discover_official_ui_authoring() {
        for query in [
            "font",
            "font size",
            "font weight",
            "typography",
            "text alignment",
            "text wrapping",
            "border padding",
            "background color",
            "how do I change font size",
            "字體",
            "字級 排版 樣式",
            "文字換行",
            "顏色 邊框 內距",
            "字體大小與排版",
            "font_size",
            "font_family",
            "font_weight",
            "line_height",
            "text_align",
            "vertical_align",
            "letter_spacing",
            "border_color",
            "border_width",
            "border_radius",
            "overflow",
        ] {
            let found = search(query);
            assert_eq!(
                found.first().map(|api| api.name.as_str()),
                Some("ui.setRoot"),
                "{query}"
            );
            assert!(
                found.iter().all(|api| api.name.starts_with("ui.")),
                "{query}"
            );
            assert!(found[0].when_to_use.contains("docs/ui-styling.md"));
            assert!(found[0].related_apis.contains(&"ui.getViewport".to_owned()));
        }
        for query in ["viewport", "portrait", "螢幕比例"] {
            assert_eq!(search(query)[0].name, "ui.getViewport", "{query}");
        }
        assert_eq!(search("ui.setRoot").len(), 1);
        assert_eq!(search("ui.getViewport").len(), 1);
        assert!(
            search("ECS元件").is_empty(),
            "UI alias matching must not capture unrelated component queries"
        );
        assert!(
            search("entity size")
                .iter()
                .any(|api| api.name == "entity.getTransform2D")
        );
    }

    #[test]
    fn scoped_background_intents_discover_composition_without_hiding_world_queries() {
        for query in [
            "card background",
            "component overlap",
            "reusable card backgrounds",
            "background_for",
            "ancestor background scope",
            "卡片背景",
            "元件重疊",
            "如何處理元件重疊",
            "组件重叠",
        ] {
            let matches = search(query);
            assert_eq!(
                matches.first().map(|api| api.name.as_str()),
                Some("ui.setRoot"),
                "{query}"
            );
            assert!(
                matches.iter().all(|api| api.name.starts_with("ui.")),
                "{query}"
            );
            let api = &matches[0];
            assert!(api.when_to_use.contains("background_for={component=id}"));
            assert!(
                api.parameters[0]
                    .meaning
                    .contains("later fully contained descendants")
            );
            assert!(api.parameters[0].meaning.contains("Exact-pair v1"));
            assert!(
                api.common_errors
                    .iter()
                    .any(|error| error.contains("actual ancestor component ID"))
            );
        }
        assert_eq!(search("ui.setRoot").len(), 1);
        assert!(
            search("physics3d overlap")
                .iter()
                .any(|api| api.name.starts_with("physics3d."))
        );
        assert!(search("ECS元件").is_empty());
    }

    #[test]
    fn shared_component_queries_discover_the_real_versioned_package_entrypoints() {
        for query in [
            "UI package",
            "official UI package",
            "@unone/ui package",
            "@unone/ui",
            "shared components",
            "reusable components",
            "shared UI controls",
            "component styling",
            "card component",
            "UI components",
            "components",
            "官方UI套件",
            "共用元件",
            "共用 UI 元件",
            "共用UI元件",
            "共用UI組件",
            "UI元件",
            "共享UI组件",
            "主題樣式",
        ] {
            let found = search(query);
            assert_eq!(
                found.first().map(|api| api.name.as_str()),
                Some("ui.components.create"),
                "{query}"
            );
            assert!(
                found.iter().any(|api| api.name == "ui.components.info"),
                "{query}"
            );
            assert!(
                found.iter().all(|api| api.name.starts_with("ui.")),
                "{query}"
            );
            assert!(found[0].when_to_use.contains("docs/ui-components.md"));
        }
        assert_eq!(search("UI package version")[0].name, "ui.components.info");
        for name in [
            "ui.components.info",
            "ui.components.create",
            "ui.components.composeStyle",
            "ui.components.id",
        ] {
            let found = search(name);
            assert_eq!(found.len(), 1, "{name}");
            assert_eq!(found[0].name, name);
        }
        assert!(describe("ui.components.button").is_some());
        assert!(describe("ui.component").is_none());
        assert!(search("UI package unfindable").is_empty());
        assert!(search("ECS元件").is_empty());
        assert!(
            search("entity size")
                .iter()
                .any(|api| api.name == "entity.getTransform2D")
        );
        assert!(
            search("physics3d overlap")
                .iter()
                .any(|api| api.name.starts_with("physics3d."))
        );

        let create = describe("ui.components.create").unwrap();
        assert_eq!(create.parameters[0].type_name, "UiComponentsTheme?");
        assert!(create.returns.contains("UiComponentKit"));
        assert!(create.returns.contains("UiComponentNode"));
        assert!(
            create.parameters[0]
                .meaning
                .contains("flattened UiPlacement")
        );
        assert!(
            create.parameters[0]
                .meaning
                .contains("background_for={component=id}")
        );
        assert!(
            create
                .frame_semantics
                .contains("padding merges by edge and RGBA arrays replace")
        );
        assert!(
            create
                .when_not_to_use
                .contains("Themes, content, state, actions and geometry belong to project Luau")
        );
        assert!(
            create
                .common_errors
                .iter()
                .any(|error| error.contains("UI_PACKAGE_NOT_DECLARED"))
        );
        let info = describe("ui.components.info").unwrap();
        assert!(
            info.when_to_use
                .contains("Available without a runtime_packages declaration")
        );
        assert!(info.returns.contains("declared:boolean"));
    }

    #[test]
    fn aggregate_press_intent_is_scoped_and_describes_the_existing_snapshot() {
        for query in ["input.hasPressedActions","hasPressedActions","any pressed action","has pressed actions","any semantic press edge","是否有按下動作","任意按下事件"] {
            assert_eq!(search(query).first().map(|api|api.name.as_str()),Some("input.hasPressedActions"),"{query}");
        }
        for query in ["any pressed action unfindable","any held action","any text activity"] {
            assert!(!search(query).iter().any(|api|api.name=="input.hasPressedActions"),"{query}");
        }
        let api=describe("input.hasPressedActions").unwrap();
        assert!(api.parameters.is_empty());assert!(api.purpose.contains("O(1)"));
        assert!(api.frame_semantics.contains("same pressed set as wasPressed"));
        assert!(api.when_not_to_use.contains("whole update"));
        assert!(typings().contains("hasPressedActions: () -> boolean"));
        assert!(describe("input.hasPressedAction").is_none());
    }

    #[test]
    fn ui_authoring_intents_rank_callable_controls_and_non_consuming_edges() {
        for (queries, expected) in [
            (&["button click", "button pressed", "buttonclick", "按鈕點擊", "按钮点击", "按一下", "按下瞬間", "按下瞬间"][..], "input.wasPressed"),
            (&["release", "button released", "放開", "放开"][..], "input.wasReleased"),
            (&["hold", "button held", "長按", "长按"][..], "input.isDown"),
            (&["create button", "button component", "建立按鈕", "建立按钮"][..], "ui.components.button"),
            (&["slider component", "slider drag", "slider value", "create interactive slider", "draggable numeric slider", "可拖曳滑桿", "滑桿", "滑杆", "滑桿拖曳", "如何使用滑桿數值"][..], "ui.components.createSlider"),
            (&["combobox", "dropdown", "下拉選單", "下拉选单"][..], "ui.components.combobox"),
            (&["scrollview", "scroll view", "捲動容器", "滚动容器", "scroll inertia", "scrollview deceleration", "慣性捲動", "捲動減速設定"][..], "ui.components.scrollView"),
            (&["virtual list", "虛擬清單", "虚拟列表"][..], "ui.components.virtualList"),
            (&["virtual grid", "虛擬網格", "虚拟网格"][..], "ui.components.virtualGrid"),
            (&["UI types", "UI 型別", "UI 类型引导"][..], "ui.components.create"),
            (&["component relative coordinates", "元件座標", "相对坐标"][..], "ui.components.component"),
        ] {
            for query in queries {
                let found = search(query);
                assert_eq!(found.first().map(|api| api.name.as_str()), Some(expected), "{query}");
                assert!(found.iter().all(|api| api.name.starts_with("ui.") || api.name.starts_with("input.")), "{query}");
            }
        }
        for query in ["button click unfindable", "particle hold", "entity release", "UI package unfindable", "ECS元件"] {
            assert!(search(query).is_empty(), "{query}");
        }
        for method in ["text", "button", "slider", "createSlider", "createResponsiveLayout", "combobox", "panel", "image", "component", "screen", "scrollView", "virtualList", "virtualGrid"] {
            let name = format!("ui.components.{method}");
            let found = search(&name);
            assert_eq!(found.len(), 1, "{name}");
            assert_eq!(found[0].name, name);
            assert!(found[0].example.contains(&format!("api.ui.components.{method}(")), "{name}");
        }
        let pressed = describe("input.wasPressed").unwrap();
        assert!(pressed.frame_semantics.contains("Only successful ticks"));
        assert!(pressed.side_effects.iter().any(|text| text.contains("never consumes")));
        assert!(describe("input.isActionJustPressed").is_none());
        assert!(describe("ui.component").is_none());
    }

    #[test]
    fn responsive_intents_discover_the_shared_model_without_cross_family_matches() {
        for query in ["responsive", "responsive layout", "adaptive UI layout", "breakpoints", "row", "column", "grid", "row column grid layout", "create shared responsive layout", "responsive layout types", "scroll responsive layout", "自適應", "自適應排版", "自适应布局", "響應式斷點", "响应式断点", "如何使用自適應排版", "橫排", "直排", "網格"] {
            let found = search(query);
            assert_eq!(found.first().map(|api| api.name.as_str()), Some("ui.components.createResponsiveLayout"), "{query}");
            assert!(found.iter().all(|api| api.name.starts_with("ui.")), "{query}");
            assert!(found[0].when_to_use.contains("docs/ui-responsive.md"));
            assert!(found[0].when_to_use.contains("UiResponsiveLayoutOptions<T>"));
            assert!(found[0].returns.contains("UiResponsiveLayout<T>"));
            assert!(search(&format!("{query} unfindable")).is_empty(), "{query}");
        }
        for query in ["particle responsive", "entity row", "virtual responsive layout", "自適應未知排版", "responsive click", "responsive wrap"] {
            assert!(search(query).is_empty(), "{query}");
        }
        assert_eq!(search("virtual grid")[0].name, "ui.components.virtualGrid");
        assert_eq!(search("font size")[0].name, "ui.setRoot");
        assert_eq!(search("viewport")[0].name, "ui.getViewport");
        let exact = search("ui.components.createResponsiveLayout");
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].parameters[0].type_name, "UiResponsiveLayoutOptions<T>");
        assert!(exact[0].frame_semantics.contains("highest minAspect <= viewport.aspect"));
        assert!(describe("ui.components.create").unwrap().returns.contains("UiResponsiveLayout<T>"));
    }

    #[test]
    fn composed_ui_queries_consume_known_words_within_one_capability_family() {
        for (queries, expected) in [
            (&["按住按鈕", "按住 按鈕", "如何使用按住按鈕", "hold down button", "held semantic button"][..], "input.isDown"),
            (&["兩個讀者按下瞬間", "多個讀者重複讀取按下瞬間", "multiple readers press", "two readers read button press", "both readers same snapshot pressed"][..], "input.wasPressed"),
            (&["可捲動清單", "建立可捲動清單", "可滚动列表", "scrollable list", "create shared scrollable list", "scroll list"][..], "ui.components.scrollView"),
            (&["文字字重", "文字 字重", "系統字體字重", "system font", "default system font family", "text font weight"][..], "ui.setRoot"),
            (&["settings screen", "preferences screen", "設定畫面", "設置界面", "建立偏好設定畫面"][..], "ui.components.screen"),
        ] {
            for query in queries {
                let matches = search(query);
                assert_eq!(matches.first().map(|api| api.name.as_str()), Some(expected), "{query}");
                assert!(matches.iter().all(|api| api.name.starts_with("ui.") || api.name.starts_with("input.")), "{query}");
                if expected == "ui.components.scrollView" {
                    assert!(matches.iter().any(|api| api.name == "ui.components.virtualList"), "{query}");
                    assert!(matches[0].when_to_use.contains("docs/ui-scroll.md"), "{query}");
                } else if expected == "ui.setRoot" {
                    assert!(matches[0].when_to_use.contains("docs/ui-styling.md"), "{query}");
                }
                assert!(search(&format!("{query} unfindable")).is_empty(), "{query}");
            }
        }
        for query in [
            "按住按鈕未知", "未知按住按鈕", "兩個讀者未知按下瞬間",
            "可捲動未知清單", "文字字重未知", "系統未知字體",
            "字體未知", "未知元件重疊", "共用UI元件未知",
            "settings screen unfindable", "設定畫面未知",
            "particle hold", "entity release", "particle scrollable list",
            "entity system font", "button click unfindable", "UI package unfindable",
            "調整音量", "選擇品質",
        ] {
            assert!(search(query).is_empty(), "{query}");
        }
        assert_ne!(search("system").first().map(|api| api.name.as_str()), Some("ui.setRoot"));
        assert!(!search("settings").iter().any(|api| api.name == "ui.components.screen"));
        for name in ["input.isDown", "input.wasPressed", "ui.components.scrollView", "ui.components.virtualList", "ui.setRoot"] {
            let matches = search(name);
            assert_eq!(matches.len(), 1, "{name}");
            assert_eq!(matches[0].name, name);
        }
    }

    #[test]
    fn visual_intents_discover_native_particles_before_external_effects() {
        for query in [
            "vfx",
            "explosion",
            "thruster",
            "fire",
            "sparks",
            "smoke",
            "粒子特效",
            "爆炸",
            "尾焰",
            "how do I make thruster fire?",
        ] {
            let matches = search(query);
            assert_eq!(
                matches.first().map(|api| api.name.as_str()),
                Some("particle.play"),
                "{query}"
            );
            assert_eq!(
                matches
                    .iter()
                    .filter(|api| api.name.starts_with("particle."))
                    .count(),
                6,
                "{query}"
            );
            assert!(
                matches.iter().all(|api| api.name.starts_with("particle.")
                    || api.name.starts_with("effect.")
                    || (query == "vfx" && api.name.starts_with("shader."))),
                "unrelated visual search results for {query}"
            );
            let native_last = matches
                .iter()
                .rposition(|api| api.name.starts_with("particle."))
                .unwrap();
            let external_first = matches
                .iter()
                .position(|api| api.name.starts_with("effect."))
                .unwrap();
            assert!(native_last < external_first, "{query}");
        }
    }

    #[test]
    fn exact_api_and_explicit_effekseer_queries_keep_their_intent() {
        assert_eq!(
            search(" PARTICLE.PLAY ")
                .iter()
                .map(|api| api.name.as_str())
                .collect::<Vec<_>>(),
            vec!["particle.play"]
        );
        assert_eq!(
            search("effect.spawn")
                .iter()
                .map(|api| api.name.as_str())
                .collect::<Vec<_>>(),
            vec!["effect.spawn"]
        );
        let external = search("Effekseer explosion");
        assert!(!external.is_empty());
        assert!(external.iter().all(|api| api.name.starts_with("effect.")));
        // An unrelated word must not broaden the query to every position API.
        assert!(search("unfindable position").is_empty());
        assert!(search("???").is_empty());
    }

    #[test]
    fn generic_effect_words_preserve_explicit_shader_intent() {
        for query in ["shader effects", "custom shader effects", "shader vfx"] {
            let matches = search(query);
            assert!(!matches.is_empty(), "{query}");
            assert_eq!(matches[0].name, "shader.setMaterial", "{query}");
            assert!(
                matches.iter().all(|api| api.name.starts_with("shader.")),
                "{query}"
            );
        }
        // Specific exhaust/impact queries still guide ordinary effect authoring
        // to native particles before the external Effekseer integration.
        assert!(
            search("thruster fire")
                .iter()
                .all(|api| !api.name.starts_with("shader."))
        );
    }

    #[test]
    fn native_and_external_effect_descriptions_explain_authoring_and_ownership() {
        let native = describe("particle.play").unwrap();
        assert!(native.purpose.contains("declarative JSON"));
        assert!(native.when_to_use.contains("docs/native-particles.md"));
        assert!(native.when_to_use.contains("docs/particle.schema.json"));
        assert!(native.when_to_use.contains("/web/particle-lab/"));
        assert!(native.related_apis.contains(&"effect.spawn".to_string()));

        let external = describe("effect.spawn").unwrap();
        assert!(external.purpose.contains("external Effekseer"));
        assert!(external.related_apis.contains(&"particle.play".to_string()));
        assert!(
            external
                .when_not_to_use
                .contains("separate native particle APIs do simulate")
        );
        assert!(
            !external
                .when_not_to_use
                .contains("engine neither simulates particles")
        );
    }

    #[test]
    fn retained_artwork_discovery_exposes_the_resource_lifecycle_and_cheap_instance_contract() {
        let define=describe("ui.imageBatch.define").unwrap();
        assert!(define.purpose.contains("retained"));
        assert!(define.frame_semantics.contains("Identical content preserves"));
        assert!(define.when_to_use.contains("retained-image-artwork"));
        assert_eq!(search("ui.imageBatch.define")[0].name,"ui.imageBatch.define");
        assert!(describe("ui.imageBatch.remove").unwrap().common_errors.iter().any(|error|error.contains("UI_IMAGE_BATCH_IN_USE")));
        for query in ["2D GPU artwork","image batching","image batch pixel snap","retained images","many images","camera pan","大量圖片","大量 图片","相機平移"] {
            let matches=search(query);
            assert_eq!(matches.first().map(|entry|entry.name.as_str()),Some("ui.imageBatch.define"),"{query}");
            assert!(matches.iter().any(|entry|entry.name=="ui.components.imageBatch"),"{query}");
            assert!(matches.iter().all(|entry|!entry.name.starts_with("projected.")),"{query}");
            assert!(search(&format!("{query} unfindable")).is_empty(),"{query}");
        }
        assert_eq!(search("projected.set")[0].name,"projected.set");
        assert_eq!(search("ui.components.image")[0].name,"ui.components.image");
        assert_eq!(search("ui image")[0].name,"ui.components.image");
    }

    #[test]
    fn empty_query_is_the_complete_index_without_empty_warning() {
        let result = api_search_result(Path::new("missing-project"), "");
        let report = result.value.expect("search should return a report");

        assert!(result.ok);
        assert!(result.diagnostics.is_empty());
        assert_eq!(report.query, "");
        assert_eq!(report.matches.len(), search("").len());
        assert!(!report.matches.is_empty());
        assert!(report.suggested_next_actions.is_empty());
    }

    #[test]
    fn no_match_keeps_success_and_has_fixed_discovery_guidance() {
        let result = api_search_result(Path::new("missing-project"), "attack");
        let report = result
            .value
            .as_ref()
            .expect("search should return a report");
        let diagnostic = result
            .diagnostics
            .first()
            .expect("no-match search should explain the next step");

        assert!(result.ok);
        assert_eq!(report.query, "attack");
        assert!(report.matches.is_empty());
        assert_eq!(diagnostic.code, "API_SEARCH_EMPTY");
        assert!(matches!(
            diagnostic.severity,
            crate::diagnostics::DiagnosticSeverity::Warning
        ));
        assert_eq!(
            diagnostic.facts,
            serde_json::json!({
                "search_scope": "public_engine_api",
                "query": "attack",
                "match_count": 0,
            })
        );
        assert!(diagnostic.explanation.contains("game-owned composition"));
        assert_eq!(diagnostic.suggested_actions.len(), 2);
        assert_eq!(
            diagnostic
                .suggested_actions
                .iter()
                .map(|action| action.action.as_str())
                .collect::<Vec<_>>(),
            vec!["search_api_index", "list_systems"]
        );
        assert!(
            diagnostic
                .suggested_actions
                .iter()
                .all(|action| action.command.is_none())
        );

        assert_eq!(report.suggested_next_actions.len(), 2);
        let full_index = &report.suggested_next_actions[0];
        assert_eq!(full_index.action, "search_api_index");
        assert!(full_index.ready);
        assert_eq!(full_index.executable.as_deref(), Some("game"));
        assert_eq!(
            full_index
                .argv
                .as_ref()
                .expect("full index should have argv"),
            &vec![
                "api".to_string(),
                "search".to_string(),
                String::new(),
                "--json".to_string(),
            ]
        );

        let systems = &report.suggested_next_actions[1];
        assert_eq!(systems.action, "list_systems");
        assert!(!systems.ready);
        assert!(systems.executable.is_none());
        assert!(systems.argv.is_none());
        assert!(!systems.reason.is_empty());
        assert!(systems.diagnostic.is_some());
    }

    #[test]
    fn matching_query_keeps_existing_search_results_without_diagnostic() {
        let result = api_search_result(Path::new("missing-project"), "position");

        assert!(result.ok);
        assert!(
            !result
                .value
                .as_ref()
                .expect("search should return a report")
                .matches
                .is_empty()
        );
        assert!(result.diagnostics.is_empty());
        assert!(
            result
                .value
                .as_ref()
                .expect("search should return a report")
                .suggested_next_actions
                .is_empty()
        );
    }

    /// Top-level fields of every `export type Name = {` table in the typings.
    fn luau_type_fields(types: &str) -> std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>> {
        let mut out = std::collections::BTreeMap::<String, std::collections::BTreeMap<String, String>>::new();
        let mut bases = Vec::<(String, String)>::new();
        let mut current: Option<String> = None;
        for line in types.lines() {
            if let Some(rest) = line.strip_prefix("export type ") {
                // `Name = {` or an intersection `Name = Base & {`.
                current = rest.split_once(" = ").and_then(|(name, body)| {
                    let base = body.strip_suffix('{')?.trim().strip_suffix('&').map(str::trim);
                    if base.is_none() && !body.trim().eq("{") {
                        return None;
                    }
                    let name = name.split('<').next().unwrap().trim().to_string();
                    if let Some(base) = base {
                        bases.push((name.clone(), base.to_string()));
                    }
                    out.entry(name.clone()).or_default();
                    Some(name)
                });
                continue;
            }
            if line.starts_with('}') {
                current = None;
                continue;
            }
            let (Some(name), Some(field)) = (&current, line.strip_prefix("    ")) else { continue };
            if field.starts_with(' ') || field.starts_with("--") {
                continue;
            }
            if let Some((key, ty)) = field.split_once(':')
                && !key.is_empty()
                && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                out.get_mut(name).unwrap().insert(key.to_string(), ty.trim().trim_end_matches(',').to_string());
            }
        }
        for (name, base) in bases {
            let inherited = out.get(&base).cloned().unwrap_or_default();
            let own = out.get_mut(&name).unwrap();
            for (key, ty) in inherited {
                own.entry(key).or_insert(ty);
            }
        }
        out
    }

    /// Resolve `a.b.c` through EngineApi's typed fields to the member's type.
    fn resolve_typed_path<'a>(
        fields: &'a std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
        path: &str,
    ) -> Option<&'a String> {
        let mut owner = fields.get("EngineApi")?;
        let mut segments = path.split('.').peekable();
        while let Some(segment) = segments.next() {
            let ty = owner.get(segment)?;
            if segments.peek().is_none() {
                return Some(ty);
            }
            let name: String = ty.trim_start_matches('(').chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            owner = fields.get(&name)?;
        }
        None
    }

    /// Every documented API must resolve to a field of its own namespace type,
    /// or `check --types` silently stops covering it. A bare member-name match
    /// anywhere in the file (e.g. `set:` in another namespace) is not enough.
    #[test]
    fn the_type_contract_covers_every_documented_api() {
        let fields = luau_type_fields(typings());
        let missing: Vec<_> = descriptors()
            .into_iter()
            .map(|descriptor| descriptor.name)
            .filter(|name| resolve_typed_path(&fields, name).is_none())
            .collect();
        assert!(missing.is_empty(), "APIs with no Luau type in their namespace: {missing:?}");
    }

    /// The live Luau API, the catalog and the typings must name the same
    /// functions, so `api describe` and `check --types` never drift from what
    /// a game can actually call.
    #[test]
    fn live_api_functions_match_typings_and_catalog() {
        let source = r#"
local Game = {}
function Game.start(api)
    local found = {}
    local seen = {}
    local function walk(prefix, value)
        if seen[value] then return end
        seen[value] = true
        local keys = {}
        for key in value do table.insert(keys, key) end
        table.sort(keys)
        for _, key in keys do
            local child = value[key]
            local path = if prefix == "" then key else prefix .. "." .. key
            if type(child) == "function" then table.insert(found, path)
            elseif type(child) == "table" then walk(path, child) end
        end
        seen[value] = nil -- Distinct public paths may share the same table.
    end
    walk("", api)
    api.observation.set("surface", found)
end
function Game.update(api) end
return Game
"#;
        let runtime = crate::EngineRuntime::load_source("surface", "main.luau", source, None).unwrap();
        let live: std::collections::BTreeSet<String> = runtime.semantic_observations()["surface"]
            .as_array()
            .unwrap()
            .iter()
            .map(|value| value.as_str().unwrap().to_string())
            // Engine-internal helpers that games must not call.
            .filter(|path| !path.split('.').any(|segment| segment.starts_with('_')))
            .collect();
        let fields = luau_type_fields(typings());
        let untyped: Vec<_> = live.iter().filter(|path| resolve_typed_path(&fields, path).is_none()).collect();
        assert!(untyped.is_empty(), "callable APIs missing from engine.d.luau: {untyped:?}");
        let catalog: std::collections::BTreeSet<String> = descriptors().into_iter().map(|descriptor| descriptor.name).collect();
        let phantom: Vec<_> = catalog.iter().filter(|name| !live.contains(*name)).collect();
        assert!(phantom.is_empty(), "catalog entries that are not callable at runtime: {phantom:?}");
    }
}
