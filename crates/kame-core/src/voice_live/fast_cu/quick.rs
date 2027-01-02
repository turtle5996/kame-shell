//! Live actions are decisions about one frame. Never replay them in a queue.
use super::*;
use crate::computer_session::SessionGuard;
use crate::voice_live::dialect::is_yes;
use base64::{engine::general_purpose::STANDARD, Engine};
use kame_protocol::{ComputerActResponse, Node, Os};
use std::sync::{Arc, OnceLock};
use tokio::time::{sleep, Instant};

const SETTLE: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 160 });
const RECHECK: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 300 });

#[derive(Debug, Default)]
pub(in crate::voice_live) struct QuickState {
    frame: Option<(Instant, Screenshot)>,
    unverified: Option<([i32; 2], Arc<OnceLock<Instant>>)>,
}

type Reply = (String, Option<PendingLiveImage>);

impl QuickState {
    fn show(&mut self, shot: Screenshot, message: &str) -> Reply {
        let image = PendingLiveImage {
            mime_type: shot.mime_type.clone(),
            data: shot.data_base64.clone(),
            name: Some("screen".into()),
        };
        self.frame = Some((Instant::now(), shot));
        (message.into(), Some(image))
    }
}

pub(in crate::voice_live) async fn quick_action(
    core: &AppState,
    node: &Node,
    args: &Value,
    state: &mut QuickState,
) -> Result<Reply> {
    kame_node::computer_use::authorize(node)?;
    let name = args["action"].as_str().unwrap_or_default().trim();
    if name == "screenshot" {
        return Ok(state.show(screenshot(core, &node.id).await?, "현재 화면을 확인하세요."));
    }
    if name == "list_windows" {
        let windows =
            routes::computer_action(core, &node.id, &ComputerUseAction::ListWindows).await?;
        return Ok((describe(&windows), None));
    }
    // Element handles and verified targets belong to the fast planner session.
    if matches!(name, "observe" | "invoke_element" | "set_value" | "click_verified") {
        return Err(AppError::bad_request("이 동작은 컴퓨터 작업에서만 사용할 수 있습니다."));
    }
    let active = ComputerSessions::quick(core, &node.id)?;
    let mut cancel = active.0.cancellation();
    tokio::select! {
        biased;
        _ = cancel.wait_for(|v|*v) => Err(AppError::conflict(ABORTED)),
        result = input(core, node, name, args, state, active) => result,
    }
}

async fn input(
    core: &AppState,
    node: &Node,
    name: &str,
    args: &Value,
    state: &mut QuickState,
    (mut session, guard): (SessionHandle, SessionGuard),
) -> Result<Reply> {
    let epoch = session.epoch();
    let id = &node.id;
    let click = matches!(name, "click" | "double_click" | "right_click");
    let label = args["target"].as_str().map(str::trim).filter(|s| click && !s.is_empty());
    let target_label = if click {
        let text = args["target_label"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::bad_request("클릭할 때는 target_label에 문구나 아이콘 기능을 적으세요.")
            })?;
        if label.is_some_and(|target| target != text) {
            return Err(AppError::bad_request("클릭 대상과 대상 문구가 일치하지 않습니다."));
        }
        Some(text.to_owned())
    } else {
        None
    };
    let mut before = None;
    let action = if let Some(target) = label {
        if node.os != Os::Macos {
            return Err(AppError::bad_request(
                "이 기기는 글자 탐색을 지원하지 않습니다. 최신 화면에서 좌표를 확인하세요.",
            ));
        }
        let (shot, points) = locate(core, id, target).await?;
        let &[[x, y]] = points.as_slice() else {
            let why = if points.is_empty() {
                "화면에서 해당 문구를 찾지 못해 누르지 않았습니다. 첨부 화면에서 정확한 문구를 확인하세요."
            } else {
                "같은 문구가 여러 곳에 있어 누르지 않았습니다. 어느 항목인지 사용자에게 물어보세요."
            };
            return Ok(state.show(shot, why));
        };
        before = Some(shot);
        match name {
            "right_click" => ComputerUseAction::RightClick { x, y },
            "double_click" => ComputerUseAction::DoubleClick { x, y },
            _ => ComputerUseAction::Click { x, y },
        }
    } else {
        if click || name == "scroll" {
            if let Some((_, shot)) =
                state.frame.take().filter(|(at, _)| at.elapsed() < Duration::from_secs(3))
            {
                before = Some(shot);
            } else {
                before = Some(screenshot(core, id).await?);
            }
        }
        let mut screen = before.as_ref().map(|s| (s.width, s.height, s.scale));
        prepare(core, id, name, args, &mut screen).await?
    };
    let check = match action {
        ComputerUseAction::Click { x, y }
        | ComputerUseAction::DoubleClick { x, y }
        | ComputerUseAction::RightClick { x, y } => Some((
            [x, y],
            before.ok_or_else(|| AppError::bad_request("클릭할 화면을 확인하지 못했습니다."))?,
        )),
        _ => None,
    };
    if let Some((at, ref shot)) = check {
        if state.unverified.as_ref().is_some_and(|(old, sent)| {
            near(*old, at) && sent.get().is_some_and(|t| t.elapsed() < Duration::from_secs(30))
        }) {
            return Ok(state.show(shot.clone(), "이전 클릭의 효과가 확인되지 않아 같은 곳을 다시 누르지 않았습니다. 다른 대상을 찾거나 사용자에게 확인하세요."));
        }
        // Keep the guard even if the user interrupts during verification.
        state.unverified = Some((at, Arc::new(OnceLock::from(Instant::now()))));
    }
    state.frame = None;
    let started = Instant::now();
    let request = ComputerActRequest {
        task_id: session.task_id().to_owned(),
        epoch,
        seq: session.next_seq(),
        action,
        target_label,
        approval_id: None,
    };
    let reply = match submit(core, id, &mut session, &request).await {
        Err(error) if ambiguous(&error) => {
            let (message, shot) = verify_unknown(core, id, error).await?;
            return Ok(state.show(shot, &message));
        }
        result => result?,
    };
    if reply.status == ComputerActStatus::NeedsApproval {
        // No click was sent. Start the repeat guard only if approval leads to input.
        let sent = check.map(|(at, _)| {
            let sent = Arc::new(OnceLock::new());
            state.unverified = Some((at, sent.clone()));
            sent
        });
        return defer(core, id, session, guard, request, reply, sent);
    }
    let action_ms = started.elapsed().as_millis() as u64;
    let capture = args["capture"] == true || args["capture"].as_str().is_some_and(is_yes);
    let settle_start = Instant::now();
    if click || capture {
        sleep(SETTLE).await;
    }
    tracing::info!(%id,epoch,action=name,model_ms=0u64,action_ms,settle_ms=settle_start.elapsed().as_millis() as u64,"quick computer step");
    if !click && !capture {
        return Ok(("입력을 보냈습니다. 결과는 확인하지 않았습니다.".into(), None));
    }

    let mut rechecked = false;
    loop {
        let observed = match label {
            Some(target) => locate(core, id, target).await,
            None => screenshot(core, id).await.map(|s| (s, vec![])),
        };
        let (after, matches) = match observed {
            Ok(view) => view,
            Err(error) => {
                tracing::warn!(%id, error = %error.message, "live input verification failed");
                return Ok(("입력을 보냈지만 화면을 확인할 수 없습니다. 성공으로 보고하거나 같은 입력을 반복하지 마세요.".into(), None));
            }
        };
        let Some((at, ref before)) = check else {
            return Ok(state.show(after, "입력 후 화면입니다. 목표가 달성됐는지 직접 확인하세요."));
        };
        // The virtual pointer can obscure a label. A missing OCR match by itself
        // does not prove that anything changed under the cursor.
        let change = if matches.iter().any(|&p| near(p, at)) {
            Some(false)
        } else {
            changed(before, &after, at).await
        };
        if change == Some(false) && !rechecked {
            rechecked = true;
            sleep(RECHECK).await;
            continue;
        }
        let message = match change {
            Some(true) => {
                state.unverified = None;
                "대상 주변이 달라졌습니다. 첨부 화면에서 요청한 결과를 확인한 경우에만 완료라고 말하세요."
            }
            Some(false) => "대상 문구나 주변이 그대로입니다. 성공 여부가 불분명합니다. 같은 곳을 반복하지 말고 화면을 다시 판단하세요.",
            None => "클릭 후 화면입니다. 변화 여부를 판별하지 못했습니다. 성공으로 단정하거나 재클릭하지 마세요.",
        };
        return Ok(state.show(after, message));
    }
}

async fn verify_unknown(
    core: &AppState,
    node: &str,
    error: AppError,
) -> Result<(String, Screenshot)> {
    let message = format!("{VERIFY_INPUT} {}", error.message);
    let shot = screenshot(core, node).await.map_err(|capture| {
        AppError::conflict(format!("{message} 화면 확인 실패 · {}", capture.message))
    })?;
    Ok((message, shot))
}

async fn submit(
    core: &AppState,
    node: &str,
    session: &mut SessionHandle,
    request: &ComputerActRequest,
) -> Result<ComputerActResponse> {
    session.wait_lease().await?;
    if session.epoch() != request.epoch || session.is_aborted() || session.is_steered() {
        return Err(AppError::conflict(ABORTED));
    }
    let reply = tokio::select! {
        biased;
        _ = session.interrupted() => return Err(AppError::conflict(ABORTED)),
        result = routes::computer_act(core, node, request.clone()) => result?,
    };
    match reply.status {
        ComputerActStatus::Done if reply.result.is_some() => Ok(reply),
        ComputerActStatus::NeedsApproval if request.approval_id.is_none() => Ok(reply),
        ComputerActStatus::NeedsApproval => Err(AppError::conflict(
            reply.error.unwrap_or_else(|| "승인 요청이 만료되었거나 일치하지 않습니다.".into()),
        )),
        ComputerActStatus::Done | ComputerActStatus::Canceled => Err(AppError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            reply.error.unwrap_or_else(|| "기기에서 실행 결과를 받지 못했습니다.".into()),
        )),
        _ => Err(AppError::conflict(
            reply
                .error
                .unwrap_or_else(|| format!("컴퓨터 조작이 거부되었습니다 ({:?}).", reply.status)),
        )),
    }
}

// Register before returning. Speaking the answer interrupts the original live tool,
// so the pending input must own its session and lease independently.
fn defer(
    core: &AppState,
    node: &str,
    mut session: SessionHandle,
    guard: SessionGuard,
    mut request: ComputerActRequest,
    reply: ComputerActResponse,
    click_sent: Option<Arc<OnceLock<Instant>>>,
) -> Result<Reply> {
    let id = reply
        .approval_id
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| AppError::conflict("기기에서 승인 요청 ID를 보내지 않았습니다."))?;
    let summary = reply.approval_summary.unwrap_or_else(|| "이 동작을 실행할까요?".into());
    let (finish, completion) = tokio::sync::oneshot::channel();
    let answer = session.register_confirm(id.clone(), Some(completion));
    session.emit_status(
        core,
        "confirming",
        Status { confirm_prompt: Some(summary.clone()), ..Default::default() },
    );
    let result = json!({
        "status": "pending_approval", "node": node, "summary": summary,
    });
    request.approval_id = Some(id);
    let core = core.clone();
    let node = node.to_owned();
    let deadline = Instant::now() + CONFIRM_TIMEOUT;
    tokio::spawn(async move {
        let mut guard = guard;
        let approved = tokio::select! {
            biased;
            _ = session.interrupted() => false,
            _ = tokio::time::sleep_until(deadline) => {
                guard.outcome = Some("승인 시간이 만료되어 실행하지 않았습니다.".into());
                false
            },
            answer = answer => matches!(answer, Ok(true)),
        };
        session.forget_confirm();
        if approved {
            session.emit_status(&core, "running", status_of(&request.action));
            if let Some(sent) = &click_sent {
                let _ = sent.set(Instant::now());
            }
            let outcome = match submit(&core, &node, &mut session, &request).await {
                Err(error) if ambiguous(&error) => {
                    verify_unknown(&core, &node, error).await.map(|(msg, shot)| (msg, Some(shot)))
                }
                Err(error) => Err(error),
                Ok(_) if click_sent.is_some() => {
                    sleep(SETTLE).await;
                    match screenshot(&core, &node).await {
                        Ok(shot) => Ok((
                            "클릭을 보냈습니다. 화면에서 결과를 확인하세요.".into(),
                            Some(shot),
                        )),
                        Err(error) => Ok((
                            format!("클릭을 보냈지만 화면 확인에 실패했습니다. {}", error.message),
                            None,
                        )),
                    }
                }
                Ok(_) => Ok(("입력을 보냈습니다. 결과는 확인하지 않았습니다.".into(), None)),
            };
            guard.outcome = Some(match &outcome {
                Ok((message, _)) => message.clone(),
                Err(error) => format!("실행 실패 · {}", error.message),
            });
            drop(guard);
            let _ = finish.send(outcome);
        }
    });
    Ok((result.to_string(), None))
}

fn near([x, y]: [i32; 2], [a, b]: [i32; 2]) -> bool {
    x.abs_diff(a) <= 8 && y.abs_diff(b) <= 8
}

async fn locate(core: &AppState, id: &str, target: &str) -> Result<(Screenshot, Vec<[i32; 2]>)> {
    let action = ComputerUseAction::FindText { target: target.into() };
    match routes::computer_action(core, id, &action).await? {
        ComputerUseResult::TextLocations { screenshot, points } => Ok((screenshot, points)),
        _ => Err(AppError::bad_request("화면 글자 탐색 결과가 없습니다.")),
    }
}

// Compare just the neighborhood of an icon. Exclude the cursor and click effect
// at the center. Animation elsewhere is no evidence that the input worked.
async fn changed(before: &Screenshot, after: &Screenshot, at: [i32; 2]) -> Option<bool> {
    if before == after {
        return Some(false);
    }
    if before.width != after.width || before.height != after.height || before.scale != after.scale {
        return None;
    }
    let (before, after) = (before.clone(), after.clone());
    tokio::task::spawn_blocking(move || {
        let a = patch(&before, at)?;
        let b = patch(&after, at)?;
        if a.is_empty() || a.len() != b.len() {
            return None;
        }
        let diff = a.iter().zip(b).filter(|(x, y)| x.abs_diff(*y) >= 28).count();
        // A small button may only cover 5% of the ring outside the pointer.
        Some(diff * 20 >= a.len())
    })
    .await
    .ok()
    .flatten()
}

fn patch(shot: &Screenshot, [x, y]: [i32; 2]) -> Option<Vec<u8>> {
    let bytes = STANDARD.decode(&shot.data_base64).ok()?;
    let mut decoder = jpeg_decoder::Decoder::new(bytes.as_slice());
    decoder.set_max_decoding_buffer_size(16 * 1024 * 1024);
    let (w, h) = decoder.scale(1, 1).ok()?;
    let pixels = decoder.decode().ok()?;
    let channels = decoder.info()?.pixel_format.pixel_bytes();
    let mut out = vec![];
    let sx = shot.width as f64 / w as f64 / shot.scale;
    let sy = shot.height as f64 / h as f64 / shot.scale;
    for (i, pixel) in pixels.chunks_exact(channels).enumerate() {
        let dx = ((i % w as usize) as f64 + 0.5) * sx - x as f64;
        let dy = ((i / w as usize) as f64 + 0.5) * sy - y as f64;
        if dx.abs() <= 48.0 && dy.abs() <= 32.0 && dx * dx + dy * dy > 20.0 * 20.0 {
            out.extend_from_slice(pixel);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_local_changes_count_even_at_retina_scale() {
        let frame = |bytes: &[u8]| Screenshot {
            width: 512,
            height: 320,
            scale: 2.0,
            mime_type: "image/jpeg".into(),
            data_base64: STANDARD.encode(bytes),
        };
        let before = frame(include_bytes!("../../../tests/fixtures/button.jpg"));
        let after = frame(include_bytes!("../../../tests/fixtures/blank.jpg"));
        assert_eq!(changed(&before, &after, [52, 126]).await, Some(true));
        assert_eq!(changed(&before, &after, [202, 126]).await, Some(false));
        assert_eq!(changed(&before, &frame(b"invalid"), [52, 126]).await, None);
    }
}
