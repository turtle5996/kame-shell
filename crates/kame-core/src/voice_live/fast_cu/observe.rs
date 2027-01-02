//! Keep screen data in tool responses, never in planner instructions.
use super::*;

const SETTLE: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 600 });
const POLL: Duration = Duration::from_millis(100);

pub(super) fn flag(value: &Value) -> Result<bool> {
    match value {
        Value::Null => Ok(false),
        Value::Bool(b) => Ok(*b),
        Value::String(s) if s == "true" || s == "false" => Ok(s == "true"),
        _ => Err(AppError::bad_request("expected true or false")),
    }
}

fn cell(s: &str, limit: usize) -> String {
    s.chars()
        .take(limit)
        .map(|c| match c {
            '\u{061c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => ' ',
            c if c.is_control() => ' ',
            _ => c,
        })
        .collect()
}

// JSON cells keep quotes and fake tool calls inside a single field even when
// the CLI replays the history as one JSON part per line.
pub(super) fn table(view: &ScreenObservation) -> Value {
    let mut rows = Vec::new();
    let mut budget = 8192 - 1; // Opening bracket, then a comma or closing bracket per row.
    for e in view.elements.iter().take(64) {
        // Never truncate or rewrite a handle into a different one.
        if e.id.is_empty() || cell(&e.id, 96) != e.id {
            continue;
        }
        let row = json!([
            e.id,
            cell(&e.role, 32),
            cell(&e.label, 96),
            e.value.as_deref().map(|s| cell(s, 96)),
            e.enabled,
            e.focused,
            e.x,
            e.y,
            e.width,
            e.height,
            cell(&e.source, 16)
        ]);
        let size = row.to_string().len() + 1;
        if size > budget {
            break;
        }
        budget -= size;
        rows.push(row);
    }
    json!({
        "app": cell(&view.app, 64), "window_title": cell(&view.window_title, 120),
        "screen_hash": cell(&view.screen_hash, 64),
        "capabilities": view.capabilities.iter().take(16).map(|s| cell(s, 40)).collect::<Vec<_>>(),
        "columns": ["id","role","label","value","enabled","focused","x_pt","y_pt","width_pt","height_pt","source"],
        "omitted": view.elements.len() - rows.len(), "elements": rows,
    })
}

fn changed(before: &ScreenObservation, now: &ScreenObservation) -> bool {
    before.app != now.app
        || before.window_title != now.window_title
        || (!before.screen_hash.is_empty()
            && !now.screen_hash.is_empty()
            && before.screen_hash != now.screen_hash)
}

/// Whether the node does not know how to observe, as opposed to failing at it,
/// such as for lack of an OCR program.
fn unsupported(error: &AppError) -> bool {
    // A remote axum JSON rejection (unknown enum variant) can arrive through
    // the hub as a 502 containing the original 422.
    match error.status.as_u16() {
        404 | 405 | 422 => true,
        501 => error.message.contains("observe"),
        502 => error.message.contains("422") || error.message.contains("지원하지 않습니다"),
        _ => false,
    }
}

fn interruption(session: &mut SessionHandle) -> Option<Interrupt> {
    if session.is_aborted() {
        return Some(Interrupt::Abort);
    }
    session.is_steered().then_some(Interrupt::Steer)
}

pub(super) struct Observer {
    legacy: bool,
    pub(super) last: Option<ScreenObservation>,
    settle: Duration,
    poll: Duration,
}

impl Default for Observer {
    fn default() -> Self {
        Self { legacy: false, last: None, settle: SETTLE, poll: POLL }
    }
}

impl Observer {
    pub(super) fn record(
        &mut self,
        result: ComputerUseResult,
        screen: &mut Option<(u32, u32, f64)>,
    ) -> Option<Screenshot> {
        let shot = match result {
            ComputerUseResult::Observation(mut view) => {
                let shot = view.screenshot.take();
                self.last = Some(view);
                shot
            }
            ComputerUseResult::Screenshot(shot) => {
                self.last = None;
                Some(shot)
            }
            _ => return None,
        };
        if let Some(s) = &shot {
            *screen = Some((s.width, s.height, s.scale));
        }
        shot
    }

    pub(super) async fn dispatch(
        &mut self,
        core: &AppState,
        node: &str,
        session: &mut SessionHandle,
        epoch: u64,
        action: ComputerUseAction,
        label: Option<String>,
    ) -> Step {
        let ComputerUseAction::Observe { include_screenshot, .. } = action else {
            return gated_input(core, node, session, epoch, action, label).await;
        };
        let partial = if self.legacy {
            None
        } else {
            match gated_input(core, node, session, epoch, action, None).await {
                Step::Result(Err(e)) if unsupported(&e) => {
                    self.legacy = true;
                    None
                }
                Step::Result(Ok(ComputerUseResult::Observation(view)))
                    if include_screenshot && view.screenshot.is_none() =>
                {
                    Some(view)
                }
                other => return other,
            }
        };
        let shot =
            gated_input(core, node, session, epoch, ComputerUseAction::Screenshot, None).await;
        match (partial, shot) {
            (Some(mut view), Step::Result(Ok(ComputerUseResult::Screenshot(shot)))) => {
                view.screenshot = Some(shot);
                Step::Result(Ok(ComputerUseResult::Observation(view)))
            }
            // The elements are of use without an image, for which a permission may be
            // missing. A conflict means that the task has lost the desktop.
            (Some(view), Step::Result(Err(error)))
                if error.status != axum::http::StatusCode::CONFLICT
                    && interruption(session).is_none() =>
            {
                tracing::warn!(%node, error = %error.message, "observed without a screenshot");
                Step::Result(Ok(ComputerUseResult::Observation(view)))
            }
            (_, other) => other,
        }
    }

    /// Waits until the screen has reacted to input and then shows the same twice
    /// in a row, but no longer than `self.settle`.
    pub(super) async fn settle(
        &mut self,
        core: &AppState,
        node: &str,
        session: &mut SessionHandle,
        epoch: u64,
    ) -> Option<Interrupt> {
        if self.settle.is_zero() {
            return None;
        }
        let deadline = tokio::time::Instant::now() + self.settle;
        let mut reacted = false;
        loop {
            // Without a prior observation take the first sample immediately.
            let delay = if self.last.is_some() { self.poll } else { Duration::ZERO };
            tokio::select! {
                biased;
                interrupt = session.interrupted() => return Some(interrupt),
                _ = tokio::time::sleep_until(deadline) => return None,
                _ = tokio::time::sleep(delay), if !self.legacy => {}
            }
            let probe =
                ComputerUseAction::Observe { include_screenshot: false, include_ocr: false };
            let read = gated_input(core, node, session, epoch, probe, None);
            match tokio::time::timeout_at(deadline, read).await {
                Ok(Step::Result(Ok(ComputerUseResult::Observation(now)))) => {
                    let moving = self.last.as_ref().map(|old| changed(old, &now));
                    self.last = Some(now);
                    if reacted && moving == Some(false) {
                        return None;
                    }
                    // Without a prior observation there is no reaction to be seen.
                    reacted |= moving != Some(false);
                }
                Ok(Step::Aborted) => return Some(Interrupt::Abort),
                Ok(Step::Result(Err(e))) if unsupported(&e) => self.legacy = true,
                _ => return interruption(session),
            }
        }
    }
}

#[cfg(test)]
mod tests;
