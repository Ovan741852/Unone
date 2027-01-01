//! A declared render pipeline (ADR 0048) as one frame's pass switches and
//! post settings.

/// bloom.wgsl `Look`: seven vec4s.
pub(super) const LOOK_FLOATS: usize = 28;

/// One frame of a declared render pipeline (ADR 0048), or None to keep the
/// built-in passes. Bloom is (threshold, strength); tone is (aces, exposure).
/// Colours are linear, converted from the declared "#rrggbb" sRGB text.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(super) struct PostSettings {
    pub(super) ao: Option<f32>,
    pub(super) fog: Option<Fog>,
    pub(super) bloom: Option<(f32, f32)>,
    pub(super) tone: Option<(bool, f32)>,
    pub(super) grade: Option<Grade>,
    pub(super) vignette: Option<Vignette>,
    pub(super) fxaa: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Fog {
    linear: bool,
    color: [f32; 3],
    density: f32,
    start: f32,
    end: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Grade {
    saturation: f32,
    contrast: f32,
    brightness: f32,
    tint: [f32; 3],
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Vignette {
    strength: f32,
    radius: f32,
    softness: f32,
    color: [f32; 3],
}

impl PostSettings {
    pub(super) fn any(&self) -> bool {
        self.ao.is_some()
            || self.fog.is_some()
            || self.bloom.is_some()
            || self.tone.is_some()
            || self.grade.is_some()
            || self.vignette.is_some()
            || self.fxaa
    }

    /// The bloom.wgsl `Look` uniform for this frame.
    pub(super) fn look(&self, lens: [f32; 4], has_depth: bool) -> [f32; LOOK_FLOATS] {
        let fog = self.fog;
        let grade = self.grade;
        let vignette = self.vignette;
        let fog_color = fog.map_or([0.; 3], |fog| fog.color);
        let tint = grade.map_or([1.; 3], |grade| grade.tint);
        let vignette_color = vignette.map_or([0.; 3], |vignette| vignette.color);
        [
            fog_color[0], fog_color[1], fog_color[2], fog.map_or(0., |fog| if fog.linear { 2. } else { 1. }),
            fog.map_or(0.02, |fog| fog.density), fog.map_or(0., |fog| fog.start), fog.map_or(100., |fog| fog.end), self.ao.unwrap_or(0.),
            tint[0], tint[1], tint[2], if grade.is_some() { 1. } else { 0. },
            grade.map_or(1., |grade| grade.saturation), grade.map_or(1., |grade| grade.contrast), grade.map_or(1., |grade| grade.brightness), vignette.map_or(0., |vignette| vignette.strength),
            vignette_color[0], vignette_color[1], vignette_color[2], vignette.map_or(0.6, |vignette| vignette.radius),
            vignette.map_or(0.6, |vignette| vignette.softness), lens[2], lens[3], if has_depth { 1. } else { 0. },
            lens[0], lens[1], 0., 0.,
        ]
    }
}

/// "#rrggbb" sRGB text to linear RGB, as three.js Color.set does.
fn linear_color(text: &str) -> Option<[f32; 3]> {
    let digits = text.strip_prefix('#').filter(|digits| digits.len() == 6)?;
    let channel = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok().map(|byte| srgb_to_linear(byte as f32 / 255.));
    Some([channel(0)?, channel(2)?, channel(4)?])
}

pub(crate) fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct PipelineFrame {
    pub(super) scene: bool,
    /// The least and the most of its full size a 3D world is drawn at.
    /// None where the game leaves it to the player.
    pub(super) scale: Option<[f64; 2]>,
    pub(super) post: PostSettings,
    pub(super) projected: bool,
    pub(super) ui: bool,
}

impl PipelineFrame {
    /// The kinds native executes; render() rejects others before this runs.
    /// Absent params take the same defaults as the Web player.
    pub(super) fn from_snapshot(pipeline: &unone_engine::RenderPipeline) -> Self {
        let pass = |kind: &str| pipeline.passes.iter().find(|pass| pass.kind == kind);
        let enabled = |kind: &str| pass(kind).is_some_and(|pass| pass.enabled);
        let number = |kind: &str, key: &str, fallback: f32| match pass(kind).and_then(|pass| pass.params.get(key)) {
            Some(unone_engine::RenderParam::Number(value)) => *value as f32,
            _ => fallback,
        };
        let text = |kind: &str, key: &str| match pass(kind).and_then(|pass| pass.params.get(key)) {
            Some(unone_engine::RenderParam::Text(value)) => Some(value.clone()),
            _ => None,
        };
        let color = |kind: &str, key: &str, fallback: &str| {
            text(kind, key).and_then(|value| linear_color(&value)).or_else(|| linear_color(fallback)).unwrap_or([0.; 3])
        };
        let aces = text("tonemap", "mode").as_deref() == Some("aces");
        Self {
            scene: enabled("scene"),
            scale: pass("scene").filter(|pass| ["scale", "min_scale"].iter().any(|key| pass.params.contains_key(*key))).map(|_| {
                let most = number("scene", "scale", 1.);
                [number("scene", "min_scale", most).min(most), most].map(f64::from)
            }),
            post: PostSettings {
                ao: enabled("ao").then(|| number("ao", "strength", 1.7)),
                fog: enabled("fog").then(|| Fog {
                    linear: text("fog", "mode").as_deref() == Some("linear"),
                    color: color("fog", "color", "#c8d0dc"),
                    density: number("fog", "density", 0.02),
                    start: number("fog", "start", 0.),
                    end: number("fog", "end", 100.),
                }),
                bloom: enabled("bloom").then(|| (number("bloom", "threshold", 0.55), number("bloom", "strength", 0.75))),
                tone: enabled("tonemap").then(|| (aces, number("tonemap", "exposure", 1.))),
                grade: enabled("grade").then(|| Grade {
                    saturation: number("grade", "saturation", 1.),
                    contrast: number("grade", "contrast", 1.),
                    brightness: number("grade", "brightness", 1.),
                    tint: color("grade", "tint", "#ffffff"),
                }),
                vignette: enabled("vignette").then(|| Vignette {
                    strength: number("vignette", "strength", 0.5),
                    radius: number("vignette", "radius", 0.6),
                    softness: number("vignette", "softness", 0.6),
                    color: color("vignette", "color", "#000000"),
                }),
                fxaa: enabled("fxaa"),
            },
            projected: pass("projected").is_none_or(|pass| pass.enabled),
            ui: pass("ui").is_none_or(|pass| pass.enabled),
        }
    }
}

/// Whether the project declares a post pass, on or off (one that is off may be turned on later), or a smaller world,
/// which the post chain brings to the surface's size.
pub(super) fn declares_post(package: &crate::Package) -> bool {
    #[derive(serde::Deserialize)]
    struct Project {
        config: Config,
    }
    #[derive(serde::Deserialize)]
    struct Config {
        #[serde(default)]
        render_pipeline: Option<unone_engine::RenderPipeline>,
    }
    let project = package.get("content/project.json").ok().and_then(|bytes| serde_json::from_slice::<Project>(&bytes).ok());
    project.and_then(|project| project.config.render_pipeline).is_some_and(|mut pipeline| {
        pipeline.passes.iter_mut().for_each(|pass| pass.enabled = true);
        let frame = PipelineFrame::from_snapshot(&pipeline);
        frame.post.any() || frame.scale.is_some_and(|[least, _]| least < 1.)
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_post_pass_counts_as_declared_while_it_is_off() {
        let declares = |config: serde_json::Value| {
            let project = serde_json::to_vec(&serde_json::json!({"config": config, "scene": {}})).unwrap();
            super::declares_post(&crate::Package { files: [("content/project.json".into(), project)].into(), digest: String::new(), on_demand: None, code: Default::default() })
        };
        let pipeline = |passes: serde_json::Value| serde_json::json!({"render_pipeline": {"version": 1, "passes": passes}});
        assert!(!declares(serde_json::json!({})));
        assert!(!declares(pipeline(serde_json::json!([{"id": "scene", "kind": "scene"}, {"id": "ui", "kind": "ui"}]))));
        assert!(declares(pipeline(serde_json::json!([{"id": "scene", "kind": "scene", "params": {"min_scale": 0.5}}]))));
        assert!(declares(pipeline(serde_json::json!([{"id": "scene", "kind": "scene"}, {"id": "glow", "kind": "bloom", "enabled": false}]))));
    }

    #[test]
    fn declared_post_passes_map_to_the_look_uniform_with_web_defaults() {
        let pipeline: unone_engine::RenderPipeline = serde_json::from_value(serde_json::json!({"version": 1, "passes": [
            {"id": "world", "kind": "scene"},
            {"id": "ao", "kind": "ao"},
            {"id": "haze", "kind": "fog", "params": {"mode": "linear", "color": "#ff0000", "start": 5, "end": 50}},
            {"id": "look", "kind": "grade", "params": {"saturation": 1.5}},
            {"id": "edge", "kind": "vignette", "enabled": false},
            {"id": "aa", "kind": "fxaa"}
        ]})).unwrap();
        let post = super::PipelineFrame::from_snapshot(&pipeline).post;
        assert_eq!(post.ao, Some(1.7), "absent params take the Web defaults");
        assert_eq!(post.fog.map(|fog| (fog.linear, fog.color, fog.start, fog.end)), Some((true, [1., 0., 0.], 5., 50.)));
        assert_eq!(post.grade.map(|grade| (grade.saturation, grade.contrast, grade.tint)), Some((1.5, 1., [1., 1., 1.])));
        assert!(post.vignette.is_none() && post.fxaa && post.bloom.is_none() && post.any());
        let look = post.look([0.5, 2., 0.1, 1000.], true);
        assert_eq!(&look[0..4], &[1., 0., 0., 2.], "fog colour and linear mode");
        assert_eq!(&look[4..8], &[0.02, 5., 50., 1.7], "fog density/start/end and AO strength");
        assert_eq!(look[11], 1., "grade on");
        assert_eq!(look[15], 0., "a disabled vignette has no strength");
        assert_eq!(&look[20..28], &[0.6, 0.1, 1000., 1., 0.5, 2., 0., 0.], "softness, near, far, depth, lens");
        assert_eq!(post.look([0.5, 2., 0.1, 1000.], false)[23], 0., "the 2D path has no depth for AO or fog");
        assert!(!super::PostSettings::default().any());
        // sRGB text converts to linear like three.js Color.set.
        let grey = super::linear_color("#808080").unwrap();
        assert!((grey[0] - 0.2158605).abs() < 1e-6, "{grey:?}");
        assert!(super::linear_color("808080").is_none() && super::linear_color("#80808").is_none());
    }
}
