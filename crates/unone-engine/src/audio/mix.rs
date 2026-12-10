//! The bus levels: master and per-category volume.
use super::*;

impl AudioBus {
    /// The mix, only when it differs from the configured default.
    pub(crate) fn observed_mix(&self) -> Option<AudioMix> {
        let mix = self.mix();
        (!mix.is_default(&self.config)).then(|| AudioMix {
            master: quantize_observation(mix.master),
            categories: mix
                .categories
                .into_iter()
                .map(|(name, level)| (name, quantize_observation(level)))
                .collect(),
        })
    }

    /// The bus levels as they stand right now.
    pub fn mix(&self) -> AudioMix {
        let mut categories: BTreeMap<String, f64> = self
            .config
            .categories
            .iter()
            .map(|(name, rules)| (name.clone(), rules.volume))
            .collect();
        for (name, level) in &self.category_volumes {
            categories.insert(name.clone(), *level);
        }
        AudioMix {
            master: self.master_volume.unwrap_or(1.0),
            categories,
        }
    }

    pub fn master_volume(&self) -> f64 {
        self.master_volume.unwrap_or(1.0)
    }

    pub fn set_master_volume(&mut self, volume: f64) -> Result<(), String> {
        self.master_volume = Some(check_volume(volume, "master")?);
        Ok(())
    }

    /// A category's current bus level.
    ///
    /// An undeclared category answers 1.0 rather than failing: a game may group
    /// sounds without declaring rules for the group, and reading a level is not
    /// where that should be caught.
    pub fn category_volume(&self, category: &str) -> f64 {
        self.category_volumes
            .get(category)
            .copied()
            .unwrap_or_else(|| self.config.category(category).volume)
    }

    pub fn set_category_volume(&mut self, category: &str, volume: f64) -> Result<(), String> {
        if category.trim().is_empty() {
            return Err("Audio category name must not be empty.".to_string());
        }
        let volume = check_volume(volume, category)?;
        self.category_volumes.insert(category.to_string(), volume);
        Ok(())
    }
}
