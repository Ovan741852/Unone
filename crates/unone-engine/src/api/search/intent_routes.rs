//! Intent routes: common authoring questions (safe areas, image batches,
//! responsive layout, sliders, scroll inertia, button input, fonts, control
//! constructors) resolve to callable entry points. Every term must belong to
//! the route's vocabulary, so an unknown word cannot widen a route.

use super::{fully_segment_ui_terms, is_ui_components_query};
use crate::api::{ApiDescriptor, describe};

/// Resolve common authoring questions to callable entrypoints, not imaginary
/// callbacks or the transport schema. The routes are tried in this order and
/// the first answer is final, so order matters: an empty answer ([`veto`])
/// also skips the ranked search. None lets the ranked search run.
pub(super) fn route(terms: &[&str]) -> Option<Vec<ApiDescriptor>> {
    safe_area(terms)
        .or_else(|| artwork(terms))
        .or_else(|| responsive(terms))
        .or_else(|| slider(terms))
        .or_else(|| inertia(terms))
        .or_else(|| any_press(terms))
        .or_else(|| action(terms))
        .or_else(|| font(terms))
        .or_else(|| constructor(terms))
        .or_else(|| relative_coordinates(terms))
        .or_else(|| typings(terms))
}

/// A route recognized its words but not a complete question: answer nothing,
/// rather than let the ranked search turn the words into an unrelated match.
fn veto() -> Option<Vec<ApiDescriptor>> {
    Some(Vec::new())
}

/// Whether any term is one of `aliases`.
fn has(terms: &[&str], aliases: &[&str]) -> bool {
    terms.iter().any(|term| aliases.contains(term))
}

/// Safe-area questions find the viewport and its fitting helpers.
fn safe_area(terms: &[&str]) -> Option<Vec<ApiDescriptor>> {
    let safe_area = [
        "safe", "area", "insets", "notch", "cutout", "display", "viewport", "ui", "layout", "safearea", "安全區", "安全区", "瀏海", "刘海",
    ];
    if has(terms, &["safe", "safearea", "insets", "notch", "cutout", "安全區", "安全区", "瀏海", "刘海"])
        && terms.iter().all(|term| safe_area.contains(term))
    {
        return Some(
            ["ui.getViewport", "ui.fitSafeArea", "ui.components.createResponsiveLayout"].into_iter().filter_map(describe).collect(),
        );
    }
    None
}

/// Many images, retained batches or a panning camera find image batches.
fn artwork(terms: &[&str]) -> Option<Vec<ApiDescriptor>> {
    // Ordinary artwork discovery starts with logical resources/instances. GPU
    // acceleration is a host decision; expert projected buffers stay explicit.
    let artwork = ["artwork", "image", "images", "imagebatch", "image_batch", "圖片", "图片", "圖像", "图像", "大量圖片", "大量图片"];
    let artwork_context = [
        "2d", "gpu", "ui", "retained", "batch", "batches", "batching", "resource", "resources", "camera", "pan", "panning", "transform",
        "affine", "clip", "crop", "opacity", "pixel", "snap", "pixel_snap", "tint", "many", "大量", "相機", "相机", "平移",
    ];
    if let Some(tokens) = fully_segment_ui_terms(terms, &[&artwork[..], &artwork_context[..]].concat()) {
        let image_intent = tokens.iter().any(|term| artwork.contains(term))
            && tokens.iter().any(|term| {
                ["gpu", "retained", "batch", "batches", "batching", "imagebatch", "image_batch", "many", "大量", "大量圖片", "大量图片"]
                    .contains(term)
            });
        let pan_intent = tokens.iter().any(|term| ["camera", "相機", "相机"].contains(term))
            && tokens.iter().any(|term| ["pan", "panning", "平移"].contains(term));
        if image_intent || pan_intent {
            return Some(
                ["ui.imageBatch.define", "ui.components.imageBatch", "ui.setRoot", "ui.imageBatch.remove"]
                    .into_iter()
                    .filter_map(describe)
                    .collect(),
            );
        }
    }
    None
}

/// Responsive composition finds the responsive layout; a bare responsive word finds nothing.
fn responsive(terms: &[&str]) -> Option<Vec<ApiDescriptor>> {
    // Explicit responsive composition uses the shared opt-in model. Keep this
    // vocabulary separate from virtual collections and typography: "virtual
    // grid" and "font layout" must retain their established capability routes.
    let responsive = [
        "responsive", "adaptive", "breakpoint", "breakpoints", "layout", "layouts", "createresponsivelayout", "row", "rows", "column",
        "columns", "grid", "自適應", "自适应", "響應式", "响应式", "斷點", "断点", "排版", "佈局", "布局", "橫排", "横排", "直排", "網格",
        "网格",
    ];
    let responsive_context = [
        "ui", "official", "shared", "reusable", "package", "kit", "create", "build", "component", "components", "control", "controls",
        "composition", "arrange", "arrangement", "container", "slot", "slots", "padding", "gap", "grow", "fixed", "size", "bounds",
        "region", "regions", "stage", "scroll", "viewport", "aspect", "portrait", "landscape", "compact", "wide", "resolve", "variant",
        "variants", "select", "selection", "threshold", "thresholds", "types", "typed", "typings", "官方", "共用", "套件", "建立", "元件",
        "組件", "组件", "容器", "區域", "区域", "間距", "间距", "內距", "内距", "比例", "螢幕", "屏幕", "直向", "橫向", "横向", "設定",
        "设置", "如何", "使用", "型別", "类型", "與", "与", "和",
    ];
    if let Some(tokens) = fully_segment_ui_terms(terms, &[&responsive[..], &responsive_context[..]].concat())
        && tokens.iter().any(|term| responsive.contains(term))
    {
        return Some(
            ["ui.components.createResponsiveLayout", "ui.components.create", "ui.getViewport", "ui.setRoot"]
                .into_iter()
                .filter_map(describe)
                .collect(),
        );
    }
    if has(terms, &["responsive", "adaptive", "breakpoint", "breakpoints", "createresponsivelayout"])
        || terms.iter().any(|term| ["自適應", "自适应", "響應式", "响应式", "斷點", "断点"].iter().any(|alias| term.contains(alias)))
    {
        return veto();
    }
    None
}

/// A slider finds the slider constructor and its interaction.
fn slider(terms: &[&str]) -> Option<Vec<ApiDescriptor>> {
    // A complete numeric control is the default slider route. The old semantic
    // leaf remains exactly addressable, but does not implement drag/value state.
    let slider = ["slider", "sliders", "createslider", "slidercomponent", "滑桿", "滑杆", "滑塊", "滑块"];
    let slider_context = [
        "ui", "official", "shared", "reusable", "package", "kit", "create", "build", "component", "components", "control", "controls",
        "widget", "value", "range", "drag", "dragging", "track", "capture", "pointer", "mouse", "touch", "release", "released", "step",
        "min", "max", "minimum", "maximum", "snap", "disabled", "vertical", "horizontal", "volume", "settings", "update", "change",
        "changed", "onchange", "interactive", "draggable", "numeric", "number", "set", "get", "read", "adjust", "handle", "thumb", "可",
        "互動", "互动", "數字", "数字", "控制", "調整", "调整", "讀取", "读取", "變更", "变更", "官方", "共用", "套件", "建立", "元件",
        "組件", "组件", "拖曳", "拖動", "拖动", "數值", "数值", "範圍", "范围", "步進", "步进", "放開", "放开", "垂直", "水平", "如何",
        "使用", "滑鼠", "鼠标", "觸控", "触控", "設定", "设置",
    ];
    if let Some(tokens) = fully_segment_ui_terms(terms, &[&slider[..], &slider_context[..]].concat())
        && tokens.iter().any(|term| slider.contains(term))
    {
        return Some(
            ["ui.components.createSlider", "input.getSliderInteraction", "ui.components.slider", "ui.components.create"]
                .into_iter()
                .filter_map(describe)
                .collect(),
        );
    }
    None
}

/// Scroll inertia finds the scroll containers.
fn inertia(terms: &[&str]) -> Option<Vec<ApiDescriptor>> {
    let inertia = ["inertia", "momentum", "deceleration", "friction", "慣性", "惯性", "減速", "减速"];
    let inertia_context = [
        "ui", "scroll", "scrollview", "scroll_view", "view", "virtual", "list", "grid", "scrollable", "content", "configure",
        "configuration", "set", "settings", "drag", "dragging", "enable", "enabled", "decay", "rate", "speed", "捲動", "滾動", "滚动",
        "清單", "清单", "列表", "容器", "虛擬", "虚拟", "設定", "设置", "參數", "参数", "速度", "開啟", "开启", "如何", "使用",
    ];
    if let Some(tokens) = fully_segment_ui_terms(terms, &[&inertia[..], &inertia_context[..]].concat())
        && tokens.iter().any(|term| inertia.contains(term))
    {
        return Some(
            ["ui.components.scrollView", "ui.components.virtualList", "ui.components.virtualGrid", "ui.scrollView"]
                .into_iter()
                .filter_map(describe)
                .collect(),
        );
    }
    None
}

/// "Was anything pressed" finds hasPressedActions.
fn any_press(terms: &[&str]) -> Option<Vec<ApiDescriptor>> {
    let any_press = [
        "any", "has", "haspressedactions", "pressed", "press", "edge", "edges", "action", "actions", "semantic", "input", "button",
        "buttons", "discrete", "scan", "scanning", "gate", "任何", "任意", "是否有", "按下", "動作", "动作", "事件", "離散", "离散",
        "掃描", "扫描",
    ];
    if let Some(tokens) = fully_segment_ui_terms(terms, &any_press)
        && (tokens.contains(&"haspressedactions")
            || (tokens.iter().any(|t| ["any", "has", "任何", "任意", "是否有"].contains(t))
                && tokens.iter().any(|t| ["pressed", "press", "按下"].contains(t))))
    {
        return Some(["input.hasPressedActions", "input.wasPressed"].into_iter().filter_map(describe).collect());
    }
    None
}

/// Press, release and hold find the matching input reader and the button.
fn action(terms: &[&str]) -> Option<Vec<ApiDescriptor>> {
    let press = [
        "click", "clicked", "pressed", "press", "onclick", "buttonclick", "buttonpressed", "按鈕點擊", "按钮点击", "點擊", "点击",
        "按一下", "按下", "按下瞬間", "按下瞬间", "單次觸發", "单次触发",
    ];
    let release = ["release", "released", "放開", "放开", "釋放", "释放"];
    let hold = ["hold", "held", "holding", "長按", "长按", "按住", "持續按住", "持续按住"];
    let context = [
        "button", "buttons", "input", "action", "actions", "semantic", "event", "events", "once", "ui", "was", "just", "per", "activation",
        "down", "reader", "readers", "read", "reads", "reading", "multiple", "two", "both", "repeated", "same", "snapshot", "按鈕", "按钮",
        "動作", "动作", "讀者", "读者", "讀取", "读取", "多個", "多个", "兩個", "两个", "重複", "重复", "同時", "同时", "如何", "使用",
    ];
    let action_vocabulary = [&press[..], &release[..], &hold[..], &context[..]].concat();
    let action_tokens = fully_segment_ui_terms(terms, &action_vocabulary);
    let action_terms = action_tokens.as_deref().unwrap_or(terms);
    let has_action = |aliases: &[&str]| action_terms.iter().any(|term| aliases.contains(term));
    let action_intent = if has_action(&press) {
        Some(("input.wasPressed", &press[..]))
    } else if has_action(&release) {
        Some(("input.wasReleased", &release[..]))
    } else if has_action(&hold) {
        Some(("input.isDown", &hold[..]))
    } else {
        None
    };
    if let Some((name, aliases)) = action_intent {
        if !action_terms.iter().all(|term| aliases.contains(term) || context.contains(term)) {
            return veto();
        }
        return Some([name, "ui.components.button"].into_iter().filter_map(describe).collect());
    }
    None
}

/// Font and text style find the node style APIs.
fn font(terms: &[&str]) -> Option<Vec<ApiDescriptor>> {
    // Font configuration is shared node style. "system" is accepted only with
    // an actual font/style term, never as a standalone UI intent.
    let font_terms = [
        "font", "fonts", "typeface", "typography", "font_family", "font_size", "font_weight", "line_height", "letter_spacing",
        "text_align", "vertical_align", "weight", "字體", "字体", "字型", "字級", "字号", "字重", "樣式", "样式", "排版", "style",
        "styles", "styling",
    ];
    let font_context = [
        "ui", "text", "texts", "label", "labels", "system", "default", "family", "size", "line", "height", "spacing", "alignment", "bold",
        "normal", "regular", "medium", "light", "semibold", "文字", "系統", "系统", "預設", "预设", "默認", "默认", "大小", "粗細", "粗细",
        "與", "与", "和", "如何", "調整", "调整", "使用",
    ];
    if let Some(tokens) = fully_segment_ui_terms(terms, &[&font_terms[..], &font_context[..]].concat())
        && tokens.iter().any(|term| font_terms.contains(term))
        && !is_ui_components_query(terms)
    {
        return Some(["ui.setRoot", "ui.inspect"].into_iter().filter_map(describe).collect());
    }
    None
}

/// Each `ui.components` constructor the `constructor` route finds, with the
/// words that name its control.
const CONSTRUCTORS: &[(&str, &[&str])] = &[
    ("button", &["button", "buttons", "createbutton", "建立按鈕", "建立按钮", "按鈕元件", "按钮组件", "按鈕", "按钮"]),
    ("slider", &["slider", "sliders", "slidercomponent", "滑桿", "滑杆", "滑塊", "滑块"]),
    ("combobox", &["combobox", "comboboxcomponent", "dropdown", "下拉選單", "下拉选单", "下拉框"]),
    ("scrollView", &["scrollview", "scroll_view", "scrollable", "捲動", "滾動", "滚动", "捲動容器", "滚动容器"]),
    ("virtualList", &["virtuallist", "virtual_list", "虛擬清單", "虚拟清单", "虛擬列表", "虚拟列表"]),
    ("virtualGrid", &["virtualgrid", "virtual_grid", "虛擬網格", "虚拟网格"]),
    ("screen", &["screen", "screens", "螢幕根節點", "屏幕根节点", "畫面", "画面", "界面"]),
    ("panel", &["panel", "panels", "建立面板"]),
    ("image", &["image", "images", "建立圖片", "建立图片"]),
    ("text", &["text", "建立文字"]),
];

/// Words any constructor question may add around a control name.
const CONSTRUCTOR_MODIFIERS: &[&str] = &[
    "create", "build", "constructor", "constructors", "component", "components", "control", "controls", "widget", "widgets", "ui",
    "shared", "reusable", "official", "package", "kit", "建立", "元件", "組件", "组件",
];

/// A control name finds its package constructor.
fn constructor(terms: &[&str]) -> Option<Vec<ApiDescriptor>> {
    for (method, aliases) in CONSTRUCTORS {
        let words = match *method {
            "scrollView" => &["scroll", "view", "list", "lists", "content", "可", "清單", "清单", "列表", "容器", "內容", "内容"][..],
            "virtualList" => &["virtual", "list", "虛擬", "虚拟", "清單", "清单", "列表"][..],
            "virtualGrid" => &["virtual", "grid", "虛擬", "虚拟", "網格", "网格"][..],
            "screen" => &["settings", "preferences", "設定", "设定", "設置", "设置", "偏好"][..],
            _ => &[],
        };
        let vocabulary = [*aliases, CONSTRUCTOR_MODIFIERS, words].concat();
        let Some(tokens) = fully_segment_ui_terms(terms, &vocabulary) else {
            continue;
        };
        let phrase_match = match *method {
            "scrollView" => tokens.contains(&"scroll") && tokens.iter().any(|term| ["view", "list", "lists", "content"].contains(term)),
            "virtualList" => {
                (tokens.contains(&"virtual") && tokens.contains(&"list"))
                    || (tokens.iter().any(|term| ["虛擬", "虚拟"].contains(term))
                        && tokens.iter().any(|term| ["清單", "清单", "列表"].contains(term)))
            }
            "virtualGrid" => {
                (tokens.contains(&"virtual") && tokens.contains(&"grid"))
                    || (tokens.iter().any(|term| ["虛擬", "虚拟"].contains(term))
                        && tokens.iter().any(|term| ["網格", "网格"].contains(term)))
            }
            _ => false,
        };
        if !tokens.iter().any(|term| aliases.contains(term)) && !phrase_match {
            continue;
        }
        // Preserve established typography, panel-background and screen-space
        // searches. Bare control names and explicit constructor questions use
        // the uniform package entrypoint.
        let name = format!("ui.components.{method}");
        if *method == "scrollView" {
            return Some(
                [name.as_str(), "ui.components.virtualList", "ui.components.create", "ui.components.info"]
                    .into_iter()
                    .filter_map(describe)
                    .collect(),
            );
        }
        return Some([name.as_str(), "ui.components.create", "ui.components.info"].into_iter().filter_map(describe).collect());
    }
    None
}

/// Relative coordinates find component composition.
fn relative_coordinates(terms: &[&str]) -> Option<Vec<ApiDescriptor>> {
    if has(terms, &["relative", "coordinates", "coordinate", "相對座標", "相对坐标", "元件座標", "组件坐标"])
        && terms.iter().all(|term| {
            [
                "ui", "component", "components", "children", "child", "relative", "coordinates", "coordinate", "相對座標", "相对坐标",
                "元件座標", "组件坐标",
            ]
            .contains(term)
        })
    {
        return Some(["ui.components.component", "ui.setRoot"].into_iter().filter_map(describe).collect());
    }
    None
}

/// Typing questions find the typed package entry points.
fn typings(terms: &[&str]) -> Option<Vec<ApiDescriptor>> {
    if has(terms, &["typings", "typed", "types", "型別", "类型", "型別引導", "类型引导"])
        && terms.iter().all(|term| {
            ["ui", "component", "components", "kit", "typings", "typed", "types", "型別", "类型", "型別引導", "类型引导"].contains(term)
        })
    {
        return Some(["ui.components.create", "ui.setRoot"].into_iter().filter_map(describe).collect());
    }
    None
}

#[cfg(test)]
mod tests {
    /// A route drops a name the catalogue lacks without a word, so check every
    /// name the routes list, the constructor table's included.
    #[test]
    fn every_name_a_route_lists_is_in_the_catalogue() {
        let source = include_str!("intent_routes.rs");
        let source = &source[..source.find("#[cfg(test)]").unwrap()];
        // Comments quote words too; only code counts.
        let source: String = source.lines().filter(|line| !line.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
        let literals: Vec<&str> = source.split('"').skip(1).step_by(2).collect();
        let listed = literals.iter().filter(|text| (text.starts_with("ui.") || text.starts_with("input.")) && !text.contains('{'));
        let constructors = source.split("(\"").skip(1).filter_map(|rest| {
            let (method, after) = rest.split_once('"')?;
            after.starts_with(", &[").then(|| format!("ui.components.{method}"))
        });
        let names: Vec<String> = listed.map(|name| name.to_string()).chain(constructors).collect();
        assert!(names.len() > 30, "{names:?}");
        for name in names {
            assert!(super::describe(&name).is_some(), "{name} is not in the catalogue");
        }
    }
}
