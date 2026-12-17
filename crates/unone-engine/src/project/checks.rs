//! What a project asks `verify`, its tests and its UI previews to check.
use super::*;

/// The gates this project wants `verify` to run.
///
/// The default order is the engine's opinion, not a law. A project that draws
/// no screen, or that is mid-way through acquiring assets, should be able to
/// say so once in its config rather than teaching its author to read past a
/// red line — a gate people learn to ignore is worse than a gate that says it
/// is advisory.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VerifyConfig {
    #[serde(default)]
    pub steps: Vec<VerifyStepSpec>,
}

/// One declared gate: either the bare id, or the id with its settings.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(untagged)]
pub enum VerifyStepSpec {
    Name(String),
    Detailed(VerifyStepDetail),
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct VerifyStepDetail {
    pub step: String,
    /// A failing advisory gate is reported and does not fail the run.
    #[serde(default = "default_true_flag")]
    pub required: bool,
    /// Reserved: a project-owned command as a gate. Declaring it is an error in
    /// this build rather than a step that silently never runs.
    #[serde(default)]
    pub command: Option<serde_json::Value>,
}

fn default_true_flag() -> bool {
    true
}

impl VerifyStepSpec {
    pub fn step(&self) -> &str {
        match self {
            Self::Name(name) => name,
            Self::Detailed(detail) => &detail.step,
        }
    }

    pub fn required(&self) -> bool {
        match self {
            Self::Name(_) => true,
            Self::Detailed(detail) => detail.required,
        }
    }

    pub fn reserved_command(&self) -> bool {
        matches!(self, Self::Detailed(detail) if detail.command.is_some())
    }
}

/// One test case, one file.
///
/// Unknown keys are rejected: a test file with a misspelled or invented key
/// used to load with that key ignored, so a file whose assertions lived under
/// the wrong name passed green while checking nothing.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TestSpec {
    pub name: String,
    #[serde(default = "default_test_frames")]
    pub frames: u64,
    #[serde(default = "default_test_seed")]
    pub seed: u64,
    #[serde(default)]
    pub input: BTreeMap<String, bool>,
    #[serde(default)]
    pub input_sequence: Vec<InputFrame>,
    #[serde(default)]
    pub load_save: Option<serde_json::Value>,
    /// This case's recorded host-time tape (as `game replay record` saves it),
    /// replayed instead of the project's policy; required when that policy is
    /// live or record.
    #[serde(default)]
    pub host_time: Option<crate::HostTimeTape>,
    /// What this case checks; a case with none is rejected (TEST_NO_ASSERTIONS).
    #[serde(default)]
    #[cfg_attr(feature = "dev-tools", schemars(length(min = 1)))]
    pub assertions: Vec<TestAssertion>,
}

fn default_test_frames() -> u64 {
    60
}
fn default_test_seed() -> u64 {
    42
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct TestAssertion {
    #[serde(default)]
    pub entity: Option<String>,
    #[serde(default)]
    pub field: Option<String>,
    #[serde(default)]
    pub equals: Option<f64>,
    #[serde(default)]
    pub greater_than: Option<f64>,
    #[serde(default)]
    pub less_than: Option<f64>,
    #[serde(default)]
    pub observation: Option<ObservationAssertion>,
    #[serde(default)]
    pub ui: Option<UiAssertion>,
    #[serde(default)]
    pub animation: Option<AnimationAssertion>,
    #[serde(default)]
    pub effects: Option<EffectsAssertion>,
    #[serde(default)]
    pub audio: Option<AudioAssertion>,
}

impl TestAssertion {
    pub fn validate(&self) -> Result<(), String> {
        let target_count = [
            self.observation.is_some(),
            self.ui.is_some(),
            self.animation.is_some(),
            self.effects.is_some(),
            self.audio.is_some(),
            self.entity.is_some() || self.field.is_some(),
        ]
        .into_iter()
        .filter(|present| *present)
        .count();
        if target_count != 1 {
            return Err(
                "An assertion must provide exactly one target: observation, ui, animation, effects, audio, or entity/field.".to_string()
            );
        }
        if (self.ui.is_some() || self.animation.is_some() || self.effects.is_some() || self.audio.is_some())
            && self.has_numeric_comparator()
        {
            return Err("Non-entity assertions cannot provide equals, greater_than, or less_than numeric comparators.".to_string());
        }
        if let Some(observation) = &self.observation {
            self.validate_observation(observation)?;
        }
        if let Some(animation) = &self.animation
            && animation.entity.trim().is_empty()
        {
            return Err("Animation assertion entity cannot be empty.".to_string());
        }
        if let Some(audio) = &self.audio
            && audio.events.is_none()
            && audio.loops.is_none()
        {
            return Err("An audio assertion must provide at least one of events or loops; otherwise it checks nothing.".to_string());
        }
        if self.entity.is_some() || self.field.is_some() {
            self.validate_entity()?;
        }
        Ok(())
    }

    /// An observation assertion names a key and says one thing about it: the
    /// whole value (equals), some of it (includes), or where a number lies
    /// (greater_than, less_than, or both for a range).
    fn validate_observation(&self, observation: &ObservationAssertion) -> Result<(), String> {
        if observation.key.trim().is_empty() {
            return Err("Observation assertion key cannot be empty.".to_string());
        }
        let range = observation.greater_than.is_some() || observation.less_than.is_some();
        if [observation.equals.is_some(), observation.includes.is_some(), range].into_iter().filter(|given| *given).count() != 1 {
            return Err("An observation assertion gives exactly one of equals (the whole value), includes (only the keys given), or greater_than / less_than (a number; both make a range).".to_string());
        }
        if let (Some(low), Some(high)) = (observation.greater_than, observation.less_than)
            && low >= high
        {
            return Err(format!("Observation '{}' cannot be greater than {low} and less than {high}.", observation.key));
        }
        if self.has_numeric_comparator() {
            return Err(
                "Put equals, greater_than or less_than inside observation, beside its key: {\"observation\": {\"key\": \"score\", \"greater_than\": 0}}."
                    .to_string(),
            );
        }
        Ok(())
    }

    /// An entity assertion names an entity, a supported field and exactly one
    /// numeric comparator.
    fn validate_entity(&self) -> Result<(), String> {
        if self.entity.as_deref().is_none_or(|entity| entity.trim().is_empty()) {
            return Err("An entity assertion must provide a non-empty entity.".to_string());
        }
        let field = self.field.as_deref().ok_or_else(|| "An entity assertion must provide a field.".to_string())?;
        if !matches!(field, "transform.x" | "transform.y") {
            return Err(format!("Unsupported assertion field '{field}'."));
        }
        if self.numeric_comparator_count() != 1 {
            return Err("An entity assertion must provide exactly one of equals, greater_than, or less_than.".to_string());
        }
        Ok(())
    }

    fn has_numeric_comparator(&self) -> bool {
        self.numeric_comparator_count() != 0
    }

    fn numeric_comparator_count(&self) -> usize {
        [self.equals.is_some(), self.greater_than.is_some(), self.less_than.is_some()].into_iter().filter(|present| *present).count()
    }
}

/// Full equality against one entity's published animation state.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AnimationAssertion {
    pub entity: String,
    pub equals: serde_json::Value,
}

/// Full equality against the live effect list a host would be playing.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct EffectsAssertion {
    pub equals: serde_json::Value,
}

/// Full equality against what the game asked to be heard.
///
/// `events` is what was fired on the asserted frame; `loops` is what should
/// still be playing. They are separate because a test usually cares about one
/// or the other: "the reel stopped and made a noise" is an event, "the music
/// survived the win screen" is a loop.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AudioAssertion {
    #[serde(default)]
    pub events: Option<serde_json::Value>,
    #[serde(default)]
    pub loops: Option<serde_json::Value>,
}

/// One reachable screen the layout gate should inspect.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UiPreviewSpec {
    pub name: String,
    #[serde(default = "default_preview_frames")]
    pub frames: u64,
    #[serde(default = "default_preview_seed")]
    pub seed: u64,
    /// Project-relative per-frame input replay that reaches this screen.
    #[serde(default)]
    pub input_sequence: Option<String>,
    /// Tool-only project-relative JSON save restored before Game.start.
    /// Omitted from serialized/exported project payloads and production files.
    #[serde(default, skip_serializing)]
    pub save_fixture: Option<String>,
    /// Project-relative exact image-behind-control overlap policy for this preview.
    #[serde(default)]
    pub overlap_policy: Option<String>,
}

fn default_preview_frames() -> u64 {
    1
}

fn default_preview_seed() -> u64 {
    42
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ObservationAssertion {
    pub key: String,
    /// The whole value, JSON-equal (numbers by value).
    #[serde(default, deserialize_with = "crate::physical_input::present")]
    pub equals: Option<serde_json::Value>,
    /// Only the keys given, at every depth: the observed object may hold more.
    /// Arrays still match item by item. Give this or `equals`, not both.
    #[serde(default, deserialize_with = "crate::physical_input::present")]
    pub includes: Option<serde_json::Value>,
    /// The value is a number above this. For a count or a total that the game's
    /// balance moves, say what the test is about (`kills` greater than 0)
    /// rather than the exact number one build happened to reach.
    #[serde(default)]
    pub greater_than: Option<f64>,
    /// The value is a number below this; with `greater_than`, a range.
    #[serde(default)]
    pub less_than: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "dev-tools", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct UiAssertion {
    pub equals: serde_json::Value,
}
