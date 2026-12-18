use crate::parse::Turn;
use anyhow::{Context, Result};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct ModelPrice {
    pub input: f64,
    pub output: f64,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Pricing {
    models: HashMap<String, ModelPrice>,
}

impl Default for Pricing {
    fn default() -> Self {
        Self::from_toml(include_str!("../pricing.toml")).expect("bundled pricing.toml is valid")
    }
}

impl Pricing {
    pub fn from_toml(text: &str) -> Result<Self> {
        toml::from_str(text).context("invalid pricing file")
    }

    fn lookup(&self, model: &str) -> Option<ModelPrice> {
        let exact = self.models.get(model);
        // Dated snapshots (`name-20251001`) cost the same as their alias.
        let alias = || {
            let (base, date) = model.rsplit_once('-')?;
            (date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()))
                .then(|| self.models.get(base))?
        };
        exact.or_else(alias).copied()
    }

    /// Unknown models are estimated at 0 and logged, never guessed.
    pub(crate) fn estimate(&self, model: &str, turn: &Turn) -> f64 {
        let Some(p) = self.lookup(model) else {
            tracing::warn!(model, "no price configured; recording cost as 0");
            return 0.0;
        };
        let cost = turn.input as f64 * p.input
            + turn.output as f64 * p.output
            + turn.cache_read as f64 * p.cache_read.unwrap_or(p.input * 0.1)
            + turn.cache_write as f64 * p.cache_write.unwrap_or(p.input * 1.25);
        cost / 1_000_000.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimates_each_token_class_and_snapshots() {
        let pricing = Pricing::default();
        let turn = Turn {
            input: 1_000_000,
            output: 1_000_000,
            cache_read: 1_000_000,
            cache_write: 1_000_000,
            ..Default::default()
        };
        // 4 + 20 + 0.2 + 5
        assert!((pricing.estimate("claude-opus-5-5", &turn) - 29.2).abs() < 1e-9);
        assert!(pricing.estimate("claude-haiku-4-5-20251001", &turn) > 0.0);
        assert_eq!(pricing.estimate("mystery", &turn), 0.0);
    }
}
