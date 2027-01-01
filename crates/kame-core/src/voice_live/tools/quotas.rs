//! What is left of the AI CLIs' limits.

use crate::voice_live::MAX_ANSWER_BYTES;
use kame_protocol::NodeQuotasResponse;

/// Formats a node's CLI quota response into a short Korean summary for voice readout.
pub(in crate::voice_live) fn format_quotas(
    node_name: &str,
    response: &NodeQuotasResponse,
) -> String {
    if response.providers.is_empty() {
        return format!("{node_name} 노드에 조회 가능한 AI CLI가 없습니다.");
    }
    let today = chrono::Local::now().date_naive();
    let mut lines = vec![format!("[{node_name} CLI 사용량]")];
    for provider in &response.providers {
        if let Some(err) = &provider.error {
            lines.push(format!("- {}: 조회 실패 ({err})", provider.name));
            continue;
        }
        if !provider.buckets.is_empty() {
            let parts: Vec<String> = provider
                .buckets
                .iter()
                .map(|b| {
                    let label = if b.label.trim().is_empty() { &b.window } else { &b.label };
                    let reset = b
                        .reset_at
                        .as_deref()
                        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                        .map(|dt| {
                            let local = dt.with_timezone(&chrono::Local);
                            if local.date_naive() == today {
                                format!(", {} 리셋", local.format("%H:%M"))
                            } else {
                                format!(", {} 리셋", local.format("%m/%d %H:%M"))
                            }
                        })
                        .unwrap_or_default();
                    format!(
                        "{label} 남음 {:.0}% (사용 {:.0}%{reset})",
                        b.remaining_percent, b.used_percent
                    )
                })
                .collect();
            lines.push(format!("- {}: {}", provider.name, parts.join(" / ")));
        } else if let Some(cost) = provider.today_cost_usd.filter(|&c| c > 0.0) {
            lines.push(format!("- {}: 오늘 API 비용 ${cost:.2}", provider.name));
        } else {
            lines.push(format!("- {}: 기록된 한도 없음", provider.name));
        }
    }
    kame_ai::truncate_middle(lines.join("\n"), MAX_ANSWER_BYTES)
}
