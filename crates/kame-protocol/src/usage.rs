use crate::{BackendType, Provider};
use serde::{Deserialize, Serialize};

/// What a provider reports for one finished turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TokenUsageRecord {
    pub backend_type: BackendType,
    pub provider: Provider,
    pub model: String,
    /// Uncached input only; cached input is in the two cache fields.
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    /// Always `0.0` for local backends.
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageTotals {
    pub requests: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageGroup {
    pub key: String,
    #[serde(flatten)]
    pub totals: UsageTotals,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageSummary {
    pub group_by: String,
    pub totals: UsageTotals,
    pub groups: Vec<UsageGroup>,
}

/// One limit of a subscription, such as "Gemini models, per 5 hours".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotaBucket {
    pub id: String,
    /// Short enough for a status bar, for example `Gemini 5h`.
    pub label: String,
    /// [`QuotaBucket::FIVE_HOURS`] or [`QuotaBucket::WEEKLY`].
    pub window: String,
    /// `0.0..=100.0`, like `remaining_percent`.
    pub used_percent: f64,
    pub remaining_percent: f64,
    pub reset_at: Option<String>,
}

impl QuotaBucket {
    pub const FIVE_HOURS: &'static str = "5h";
    pub const WEEKLY: &'static str = "weekly";
}

/// What is left of a provider's limits on one node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderQuota {
    pub provider: String,
    pub name: String,
    pub plan: Option<String>,
    /// When the first of the 5-hour limits resets.
    pub reset_at: Option<String>,
    pub buckets: Vec<QuotaBucket>,
    /// Spent on this node since its local midnight.
    pub today_cost_usd: Option<f64>,
    /// `live`: the buckets come from the provider. `estimated`: only the cost is
    /// known. `unavailable`: asking the provider failed, see `error`.
    pub status: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeQuotasResponse {
    pub node_id: String,
    pub fetched_at: String,
    pub providers: Vec<ProviderQuota>,
}
