//! Searching the API catalogue, in three layers: an exact name; then the
//! intent routes in search/intent_routes.rs, whose answer, even an empty
//! one, is final; then every term scored against each entry, where an
//! entry must match all terms.

use super::{ApiDescriptor, descriptors};

mod intent_routes;

/// The catalogue entries a query asks for, best first. An empty query lists
/// them all.
pub fn search(query: &str) -> Vec<ApiDescriptor> {
    let normalized = query.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return descriptors();
    }
    if let Some(exact) = descriptors()
        .into_iter()
        .find(|api| api.name.eq_ignore_ascii_case(&normalized))
    {
        return vec![exact];
    }
    // Intent aliases are scoped to a capability family: searching for "fire"
    // should discover particle authoring, not every API containing "Fire a ...".
    // All meaningful terms must match so natural-language filler does not turn
    // a multi-word request into an unrelated OR search.
    let words: Vec<&str> = normalized
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
        .filter(|word| !word.is_empty())
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    let terms: Vec<&str> = words
        .iter()
        .copied()
        .filter(|word| !is_search_filler(word))
        .collect();
    let terms = if terms.is_empty() { &words } else { &terms };
    if let Some(matches) = intent_routes::route(terms) {
        return matches;
    }
    let components_intent = is_ui_components_query(terms);
    let mut ranked: Vec<_> = descriptors()
        .into_iter()
        .filter_map(|descriptor| {
            if descriptor.name.eq_ignore_ascii_case(&normalized) {
                return Some((1000, descriptor));
            }
            let score = terms.iter().try_fold(0, |total, term| {
                search_term_score(&descriptor, term, components_intent).map(|score| total + score)
            })?;
            Some((score, descriptor))
        })
        .collect();
    ranked.sort_by(|(a, _), (b, _)| b.cmp(a));
    ranked
        .into_iter()
        .map(|(_, descriptor)| descriptor)
        .collect()
}

/// Natural-language words that do not narrow a search.
fn is_search_filler(word: &str) -> bool {
    FILLER_WORDS.contains(&word)
}

fn is_ui_components_query(terms: &[&str]) -> bool {
    let ui_context = terms.iter().any(|term| matches!(*term, "ui" | "unone"));
    let package_word = terms
        .iter()
        .any(|term| matches!(*term, "package" | "packages" | "kit"));
    (ui_context && package_word)
        || (terms.contains(&"unone") && terms.contains(&"ui"))
        || terms.iter().any(|term| {
            matches!(*term, "theme" | "themes")
                || [
                    "官方ui套件",
                    "官方ui组件",
                    "官方ui元件",
                    "共用元件",
                    "共用组件",
                    "共用ui元件",
                    "共用ui組件",
                    "共用ui组件",
                    "共享ui元件",
                    "共享ui組件",
                    "共享ui组件",
                    "ui元件",
                    "ui組件",
                    "ui组件",
                    "主題樣式",
                    "主题样式",
                ]
                .contains(term)
        })
        || (terms.iter().any(|term| {
            matches!(
                *term,
                "component" | "components" | "controls" | "widgets" | "元件" | "組件" | "组件"
            )
        }) && terms.iter().any(|term| {
            matches!(
                *term,
                "ui" | "shared"
                    | "reusable"
                    | "button"
                    | "buttons"
                    | "card"
                    | "cards"
                    | "styling"
                    | "共用"
                    | "共享"
            )
        }))
        || (terms.len() == 1 && matches!(terms[0], "component" | "components" | "widgets"))
}

/// Segment only against the current capability family's finite vocabulary.
/// English tokens stay whole; Chinese authoring phrases may omit spaces. The
/// dynamic program must consume every byte, so known substrings cannot hide an
/// unknown word or turn a cross-domain query into an OR match.
fn fully_segment_ui_terms<'a>(terms: &[&'a str], vocabulary: &[&str]) -> Option<Vec<&'a str>> {
    let mut tokens = Vec::new();
    for term in terms {
        if vocabulary.contains(term) {
            tokens.push(*term);
            continue;
        }
        if term.is_ascii() {
            return None;
        }
        let mut previous = vec![None; term.len() + 1];
        for start in 0..term.len() {
            if start != 0 && previous[start].is_none() {
                continue;
            }
            for word in vocabulary {
                if term[start..].starts_with(word) {
                    let end = start + word.len();
                    if previous[end].is_none() {
                        previous[end] = Some(start);
                    }
                }
            }
        }
        previous[term.len()]?;
        let mut end = term.len();
        let mut parts = Vec::new();
        while end > 0 {
            let start = previous[end]?;
            parts.push(&term[start..end]);
            end = start;
        }
        tokens.extend(parts.into_iter().rev());
    }
    Some(tokens)
}

/// How well one search term matches a descriptor; None when it does not. An
/// intent word claims its term for one capability family first; any other
/// term matches the descriptor's own text.
fn search_term_score(
    descriptor: &ApiDescriptor,
    term: &str,
    components_intent: bool,
) -> Option<u32> {
    if components_intent {
        if PACKAGE_TERMS.contains(&term) {
            return package_score(descriptor);
        }
        if VERSION_TERMS.contains(&term) {
            return version_score(descriptor);
        }
    }
    if is_ui_style_term(term) {
        let ui_score = ui_style_score(descriptor, term);
        if ui_score.is_some() {
            return ui_score;
        }
        // Shared visual terms may also describe world APIs. Keep those normal
        // matches available: e.g. "entity size" must not become UI-only.
        if !SHARED_STYLE_TERMS.contains(&term) {
            return None;
        }
    }
    if RESPONSIVE_TERMS.contains(&term) {
        return match descriptor.name.as_str() {
            "ui.getViewport" => Some(200),
            "ui.setRoot" => Some(100),
            _ => None,
        };
    }
    if VISUAL_EFFECT_TERMS.contains(&term) {
        return visual_score(descriptor, term);
    }
    if term == "effekseer" {
        return descriptor.name.starts_with("effect.").then_some(200);
    }
    text_score(descriptor, term)
}

/// A package word, asked with the component-package intent, ranks the
/// package's entry points.
fn package_score(descriptor: &ApiDescriptor) -> Option<u32> {
    match descriptor.name.as_str() {
        "ui.components.create" => Some(400),
        "ui.components.info" => Some(300),
        "ui.components.composeStyle" => Some(200),
        "ui.components.id" => Some(150),
        "ui.setRoot" => Some(100),
        _ => None,
    }
}

/// A version word, asked with the component-package intent, ranks the
/// package's declared metadata.
fn version_score(descriptor: &ApiDescriptor) -> Option<u32> {
    match descriptor.name.as_str() {
        "ui.components.info" => Some(600),
        "ui.components.create" => Some(250),
        _ => None,
    }
}

/// A word, or a Chinese phrase made only of known style words, about how UI
/// looks: typography, style, borders, spacing, layout.
fn is_ui_style_term(term: &str) -> bool {
    UI_STYLE_TERMS.contains(&term)
        || fully_segment_ui_terms(&[term], UI_STYLE_PHRASES)
            .is_some_and(|tokens| tokens.iter().any(|token| !UI_STYLE_FILLERS.contains(token)))
}

fn ui_style_score(descriptor: &ApiDescriptor, term: &str) -> Option<u32> {
    match descriptor.name.as_str() {
        "ui.setRoot" => Some(200),
        "ui.inspect" => Some(100),
        "ui.getViewport" if term == "layout" || term == "排版" => Some(80),
        _ => None,
    }
}

/// Visual-effect words find particles first, then effects, then shaders.
fn visual_score(descriptor: &ApiDescriptor, term: &str) -> Option<u32> {
    if descriptor.name.starts_with("particle.") {
        // Play is the entry point with authoring and preview guidance.
        Some(if descriptor.name == "particle.play" {
            200
        } else {
            150
        })
    } else if descriptor.name.starts_with("effect.") {
        Some(100)
    } else if descriptor.name.starts_with("shader.")
        && matches!(term, "vfx" | "effect" | "effects")
    {
        Some(50)
    } else {
        None
    }
}

/// The term in the descriptor's name, category, purpose or when-to-use text.
fn text_score(descriptor: &ApiDescriptor, term: &str) -> Option<u32> {
    [
        (&descriptor.name, 80),
        (&descriptor.category, 60),
        (&descriptor.purpose, 40),
        (&descriptor.when_to_use, 20),
    ]
    .into_iter()
    .find_map(|(text, score)| text.to_ascii_lowercase().contains(term).then_some(score))
}

/// Words that do not narrow a search.
const FILLER_WORDS: &[&str] = &[
    "a", "an", "and", "api", "can", "change", "adjust", "do", "for", "how", "i", "in", "is",
    "make", "my", "need", "of", "the", "please", "set", "to", "use", "using", "want", "with",
];

/// Words about the official component package (with the package intent).
const PACKAGE_TERMS: &[&str] = &[
    "ui", "unone", "official", "package", "packages", "kit", "theme", "themes", "shared",
    "reusable", "component", "components", "control", "controls", "widget", "widgets", "button",
    "buttons", "card", "cards", "style", "styles", "styling", "共用", "共享", "元件", "組件", "组件",
    "官方ui套件", "官方ui组件", "官方ui元件", "共用元件", "共用组件", "共用ui元件", "共用ui組件", "共用ui组件", "共享ui元件",
    "共享ui組件", "共享ui组件", "ui元件", "ui組件", "ui组件", "主題樣式", "主题样式",
];

/// Words about a component package's declared version (with the package intent).
const VERSION_TERMS: &[&str] = &[
    "version", "declared", "declaration", "metadata", "版本",
];

/// Words about how UI looks: typography, style, borders, spacing, layout.
const UI_STYLE_TERMS: &[&str] = &[
    "font", "fonts", "typography", "typeface", "font_family", "font_size", "font_weight",
    "line_height", "letter_spacing", "text_align", "vertical_align", "border_color",
    "border_width", "border_radius", "text", "label", "labels", "layout", "style", "styles",
    "styling", "alignment", "align", "wrap", "wrapping", "color", "colour", "background",
    "border", "borders", "padding", "spacing", "ellipsis", "overflow", "opacity", "rounded",
    "radius", "weight", "size", "line", "height", "component", "components", "card", "cards",
    "panel", "panels", "backgrounds", "background_for", "scope", "scoped", "ancestor",
    "overlap", "overlaps", "reusable", "shared", "skinning", "control", "controls", "widget",
    "widgets", "字體", "字体", "字級", "字号", "排版", "樣式", "样式", "文字", "文字換行", "文字换行", "換行", "换行", "對齊",
    "对齐", "顏色", "颜色", "邊框", "边框", "內距", "内距", "行距", "字距", "共用元件", "卡片背景", "面板背景", "元件背景",
    "組件背景", "组件背景", "元件重疊", "元件重叠", "組件重疊", "组件重叠", "背景", "重疊", "重叠", "元件", "組件", "组件", "共用组件",
    "共用", "共享", "共用ui元件", "共用ui組件", "共用ui组件", "共享ui元件", "共享ui組件", "共享ui组件", "ui元件", "ui組件",
    "ui组件",
];

/// Chinese style words a phrase may be made of, without spaces.
const UI_STYLE_PHRASES: &[&str] = &[
    "字體", "字体", "字級", "字号", "排版", "樣式", "样式", "文字換行", "文字换行", "對齊", "对齐", "邊框", "边框", "內距",
    "内距", "共用元件", "共用组件", "卡片背景", "面板背景", "元件背景", "組件背景", "组件背景", "元件重疊", "元件重叠", "組件重疊",
    "组件重叠", "大小", "與", "与", "和", "如何", "處理", "处理",
];

/// Phrase parts that alone do not make a phrase about style.
const UI_STYLE_FILLERS: &[&str] = &[
    "大小", "與", "与", "和", "如何", "處理", "处理",
];

/// Style words that also describe world APIs, so they still match by text.
const SHARED_STYLE_TERMS: &[&str] = &[
    "color", "colour", "background", "opacity", "radius", "weight", "size", "line", "height",
    "overlap", "overlaps",
];

/// Words about fitting the screen's shape.
const RESPONSIVE_TERMS: &[&str] = &[
    "responsive", "viewport", "aspect", "portrait", "landscape", "螢幕比例", "直向", "橫向",
];

/// Words about visual effects: particles first, then effects and shaders.
const VISUAL_EFFECT_TERMS: &[&str] = &[
    "vfx", "effect", "effects", "particle", "particles", "explosion", "explosions", "thruster",
    "thrusters", "exhaust", "fire", "flame", "flames", "spark", "sparks", "smoke", "trail",
    "trails", "aura", "auras", "粒子", "特效", "粒子特效", "爆炸", "尾焰", "火焰", "火花", "煙霧", "烟雾", "軌跡",
    "轨迹", "光環", "光环",
];
