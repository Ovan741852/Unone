//! Visual effects: short-lived instances of an effect asset.

use serde::Serialize;

use crate::values::{Vec2, quantize_observation, quantize_vec2};

/// A game that leaks effect handles should fail loudly, not grow forever.
const MAX_LIVE_EFFECTS: usize = 256;

/// One live effect instance the game asked a host to play.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EffectInstance {
    pub handle: String,
    pub asset: String,
    pub position: Vec2,
    pub scale: f64,
    pub rotation: f64,
    /// Frame the effect was spawned on, so a host can start it at the right
    /// point after a reload or a late join.
    pub started_frame: u64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Effects {
    live: Vec<EffectInstance>,
    next_handle: u64,
}

impl Effects {
    /// Register one live effect instance for the host to play.
    pub(crate) fn spawn(
        &mut self,
        asset: &str,
        position: Vec2,
        scale: Option<f64>,
        rotation: Option<f64>,
        frame: u64,
    ) -> Result<String, String> {
        if asset.trim().is_empty() {
            return Err("Effect asset must not be empty.".to_string());
        }
        let scale = scale.unwrap_or(1.0);
        let rotation = rotation.unwrap_or(0.0);
        if !scale.is_finite() || scale <= 0.0 {
            return Err("Effect scale must be a finite number greater than 0.".to_string());
        }
        if !rotation.is_finite() {
            return Err("Effect rotation must be finite.".to_string());
        }
        if !position.x.is_finite() || !position.y.is_finite() {
            return Err("Effect position must be finite.".to_string());
        }
        if self.live.len() >= MAX_LIVE_EFFECTS {
            return Err(format!(
                "No more than {MAX_LIVE_EFFECTS} effects may exist at once; stop effects that are no longer needed first."
            ));
        }
        self.next_handle += 1;
        let handle = format!("effect-{}", self.next_handle);
        self.live.push(EffectInstance {
            handle: handle.clone(),
            asset: asset.to_string(),
            position,
            scale,
            rotation,
            started_frame: frame,
        });
        Ok(handle)
    }

    /// Whether there was such an effect.
    pub(crate) fn stop(&mut self, handle: &str) -> bool {
        let before = self.live.len();
        self.live.retain(|effect| effect.handle != handle);
        self.live.len() != before
    }

    /// Every live effect as an observation shows it.
    pub(super) fn observed(&self) -> Vec<EffectInstance> {
        self.live.iter().map(EffectInstance::observed).collect()
    }
}

impl EffectInstance {
    /// This effect as an observation shows it, its numbers quantized.
    fn observed(&self) -> Self {
        EffectInstance {
            handle: self.handle.clone(),
            asset: self.asset.clone(),
            position: quantize_vec2(self.position),
            scale: quantize_observation(self.scale),
            rotation: quantize_observation(self.rotation),
            started_frame: self.started_frame,
        }
    }
}
