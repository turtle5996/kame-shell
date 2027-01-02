//! Writes down what the user says in a live call, word for word, and hands it
//! to the AI of a project. The live model only says when, so that a long
//! request does not get lost in its summary.

use super::{
    catalog::{ASK_NODE, SPAWN_WORKER, VOICE_NOTE},
    dialect::{ToolCall, ToolResult},
    instructions::INTERACTION_TAG,
    plain_key,
    tools::{ask_node, computer_node, find_project, AiChoice, Finished},
    LiveContext,
};
use crate::{
    discord::shorten,
    error::{AppError, Result as CoreResult},
    voice_live_files::{self, UNDECIDED},
    workers, AppState, Core,
};
use kame_protocol::{LiveFileItem, LiveServerMsg, Node, Project, SpawnWorkerRequest};
use std::{collections::HashMap, path::PathBuf};
use tokio::sync::mpsc;

/// What the user has to hear once recording begins.
pub(super) const NOTE_STARTED: &str = "네, md 파일로 기록 시작합니다.";
/// Prefix used when a desktop/mobile client shares a Live Box file into the call.
const FILE_SHARE_TAG: &str = "[라이브 보관함 파일 공유]";
/// Cap how much of a note `status` hands back to the live model.
const MAX_STATUS_BODY_BYTES: usize = 4000;

/// The time and the words.
type Line = (String, String);

#[derive(Clone)]
struct Note {
    path: PathBuf,
    created_at: String,
    title: Option<String>,
    /// As it was found, or else as it was said.
    project: Option<String>,
    node: Option<String>,
    lines: Vec<Line>,
}

impl Note {
    fn new(core: &Core) -> Self {
        let now = chrono::Local::now();
        let id = uuid::Uuid::new_v4().simple().to_string();
        let name = format!("{}-{}.md", now.format("%Y%m%d-%H%M%S"), &id[..8]);
        Self {
            path: core.store.data_dir().join("voice_notes").join(name),
            created_at: now.format("%Y-%m-%d %H:%M:%S %:z").to_string(),
            title: None,
            project: None,
            node: None,
            lines: Vec::new(),
        }
    }

    fn target(&self) -> Option<String> {
        self.project.clone().or_else(|| self.node.clone())
    }

    fn file_name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    fn markdown(&self) -> String {
        let mut text = format!(
            "# {}\n\n- 기록 시작: {}\n- 대상 프로젝트: {}\n- 대상 노드: {}\n\n## 사용자 발화 원문\n\n",
            self.title.as_deref().unwrap_or("라이브 음성 메모"),
            self.created_at,
            self.project.as_deref().unwrap_or(UNDECIDED),
            self.node.as_deref().unwrap_or(UNDECIDED),
        );
        for (i, (time, said)) in self.lines.iter().enumerate() {
            text.push_str(&format!("{}. [{time}] {said}\n", i + 1));
        }
        text
    }

    /// Replaces the file as a whole, so that a crash never leaves half of it and
    /// a write that failed is made up for by the next one.
    async fn save(&self) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            tokio::fs::create_dir_all(dir).await?;
        }
        let part = self.path.with_extension("md.part");
        tokio::fs::write(&part, self.markdown()).await?;
        tokio::fs::rename(&part, &self.path).await
    }
}

/// A note on its way to a chat, whose answer may take minutes.
pub(super) struct Dispatch {
    node_id: String,
    project_id: Option<String>,
    message: String,
    choice: AiChoice,
    file: String,
    /// The name of the project, for the user.
    pub(super) target: Option<String>,
}

impl Dispatch {
    /// Runs apart from the session, like any other tool.
    pub(super) fn start(
        self,
        core: &AppState,
        call: ToolCall,
        finished: mpsc::UnboundedSender<Finished>,
    ) {
        let core = core.clone();
        tokio::spawn(async move {
            let Self { node_id, project_id, message, choice, file, .. } = self;
            let result = ask_node(&core, &node_id, project_id, message, choice).await;
            let result = result.map_err(|error| {
                format!("{} (메모 {file}은 남아 있어 다시 보낼 수 있습니다)", error.message)
            });
            let _ = finished.send((call, result, Vec::new()));
        });
    }
}

/// What came of a call of `VOICE_NOTE`.
pub(super) struct NoteOutcome {
    /// For the model.
    pub result: ToolResult,
    /// For the user.
    pub summary: String,
    /// Set if recording started, stopped or got another target.
    pub recording: Option<LiveServerMsg>,
    /// The note, if it was written.
    pub file: Option<LiveFileItem>,
    pub dispatch: Option<Dispatch>,
}

impl NoteOutcome {
    fn new(result: impl Into<String>, summary: impl Into<String>) -> Self {
        Self {
            result: Ok(result.into()),
            summary: summary.into(),
            recording: None,
            file: None,
            dispatch: None,
        }
    }
}

#[derive(Default)]
pub(super) struct VoiceNoteRecorder {
    active: Option<Note>,
    /// Stopped recording and kept intact for later `send` or `resume`.
    paused: Option<Note>,
    /// The last cancelled note kept in memory so `resume` can rescue an accidental `cancel`.
    cancelled: Option<Note>,
    /// Notes that a chat has yet to answer, by the id of their call.
    sending: HashMap<String, Note>,
    /// The last note that could not be delivered, for another try.
    undelivered: Option<Note>,
    /// The note that was written by the call being handled.
    written: Option<PathBuf>,
}

impl VoiceNoteRecorder {
    /// Whether what the user says is being written down right now.
    pub(super) fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Why a tool may not be called now: what is being dictated is sent as the
    /// note, not as the model's summary of it.
    pub(super) fn blocks(&self, tool: &str) -> Option<String> {
        (self.is_active() && matches!(tool, ASK_NODE | SPAWN_WORKER)).then(|| {
            format!(
                "음성 메모를 기록하는 중이라 {tool}을 실행하지 않았습니다. 기록한 내용을 보내려면 \
                 {VOICE_NOTE}(action=\"send\", project=...)를, 워커로 시키려면 mode=\"worker\"를 더해 호출하세요. \
                 메모와 상관없는 요청이면 먼저 {VOICE_NOTE}(action=\"pause\")로 기록을 멈춘 뒤 다시 호출하세요."
            )
        })
    }

    /// What a client is told that does not know about the recording yet.
    pub(super) fn recording(&self) -> Option<LiveServerMsg> {
        let note = self.active.as_ref()?;
        Some(LiveServerMsg::NoteRecording { active: true, target: note.target() })
    }

    /// For a model that takes over the call.
    pub(super) fn reminder(&self) -> Option<String> {
        if let Some(note) = self.active.as_ref() {
            let target = note.target().unwrap_or_else(|| "미정".into());
            return Some(format!(
                "\n\n[음성 메모 기록 중] 이어받는 지금 사용자의 말을 md 파일로 기록하고 있다(대상: {target}). \
                 시작 안내를 반복하지 말고 짧게 맞장구치며 듣다가, 사용자가 잠시 멈추라고 하면 \
                 {VOICE_NOTE}(action=\"pause\"), 보내라고 하면 {VOICE_NOTE}(action=\"send\")를 호출한다."
            ));
        }
        let note = self.paused.as_ref()?;
        let target = note.target().unwrap_or_else(|| "미정".into());
        Some(format!(
            "\n\n[음성 메모 대기 중] 이전에 받아 적은 메모({}줄, 대상: {target})가 전송 대기 중이다. \
             사용자가 이어 적으라고 하면 {VOICE_NOTE}(action=\"resume\"), 보내라고 하면 \
             {VOICE_NOTE}(action=\"send\")를 호출한다.",
            note.lines.len()
        ))
    }

    /// Takes down something the user said or typed while recording is active.
    pub(super) async fn heard(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() || text.starts_with(INTERACTION_TAG) || text.starts_with(FILE_SHARE_TAG)
        {
            return;
        }
        let Some(note) = &mut self.active else {
            return;
        };
        note.lines.push((clock(), text.to_owned()));
        if let Err(error) = note.save().await {
            tracing::warn!(%error, path = %note.path.display(), "could not write a voice note");
        }
    }

    /// A chat has answered, or could not be asked.
    pub(super) fn finished(&mut self, call_id: &str, delivered: bool) {
        let note = self.sending.remove(call_id);
        if !delivered && note.is_some() {
            self.undelivered = note;
        }
    }

    pub(super) async fn handle(
        &mut self,
        core: &AppState,
        call: &ToolCall,
        ctx: &LiveContext,
    ) -> NoteOutcome {
        let outcome = match call.optional("action").map(|action| action.to_lowercase()).as_deref() {
            Some("start") => self.start(core, ctx, call).await,
            Some("pause") => Ok(self.pause()),
            Some("resume") => self.resume().await,
            Some("send") => self.send(core, ctx, call).await,
            Some("cancel") => Ok(self.cancel().await),
            Some("status") => Ok(self.status()),
            _ => Err(AppError::bad_request(
                "action must be one of: start, pause, resume, send, cancel, status",
            )),
        };
        let mut outcome = outcome.unwrap_or_else(|AppError { message, .. }| NoteOutcome {
            result: Err(message.clone()),
            ..NoteOutcome::new("", message)
        });
        // Also when it could not be sent afterwards.
        if let Some(path) = self.written.take() {
            match voice_live_files::inspect_note(core, &path).await {
                Ok(file) => outcome.file = Some(file),
                Err(error) => tracing::warn!(%error, "could not look at a voice note"),
            }
        }
        outcome
    }

    async fn start(
        &mut self,
        core: &AppState,
        ctx: &LiveContext,
        call: &ToolCall,
    ) -> CoreResult<NoteOutcome> {
        let mut note = self.active.clone().unwrap_or_else(|| Note::new(core));
        if let Some(title) = call.optional("title") {
            note.title = Some(one_line(&title));
        }
        let mut unknown = None;
        if call.optional("project").is_some() || call.optional("node").is_some() {
            let (project, node) = wanted(call, &note);
            // It is fine not to find it yet: sending asks again.
            match resolve(core, ctx, project.as_deref(), node.as_deref()).await {
                Ok((found_node, found)) => {
                    note.project = project.and(found).map(|p| p.name);
                    note.node = Some(found_node.name);
                }
                Err(error) => {
                    unknown = Some(error.message);
                    note.project = project.as_deref().map(one_line);
                    note.node = node.as_deref().map(one_line);
                }
            }
        }
        if let Some(extra) = call.optional("extra") {
            add_extra(&mut note.lines, extra);
        }
        note.save().await.map_err(not_written)?;
        self.written = Some(note.path.clone());
        let mut result = format!(
            "기록을 시작했습니다. 지금 바로 사용자에게 \"{NOTE_STARTED}\"라고 또렷이 말하세요. 그 뒤로는 \
             \"네, 계속 말씀하세요\"처럼 짧게만 맞장구치며 듣고, 내용을 요약하거나 다른 도구로 실행하지 \
             마세요. 사용자가 잠시 멈추고 대기하라고 하면 {VOICE_NOTE}(action=\"pause\"), 보내라고 하면 \
             {VOICE_NOTE}(action=\"send\")를 호출하세요."
        );
        if let Some(unknown) = unknown {
            result.push_str(&format!(
                " 단, 보낼 곳을 아직 찾지 못했으니({unknown}) 보내기 전에 사용자에게 확인하세요."
            ));
        }
        let summary = match note.target() {
            Some(target) => format!("md 기록 중 → {target}"),
            None => "md 기록 중".into(),
        };
        self.active = Some(note);
        self.paused = None;
        Ok(NoteOutcome { recording: self.recording(), ..NoteOutcome::new(result, summary) })
    }

    fn pause(&mut self) -> NoteOutcome {
        if let Some(note) = self.active.take() {
            let count = note.lines.len();
            let file = note.file_name();
            let target = note.target();
            self.paused = Some(note);
            let result = format!(
                "기록을 잠시 멈추고 메모({count}줄, {file})를 보관해 두었습니다. 이제부터 하는 잡담은 \
                 기록되지 않으며, 사용자가 이어 적으라고 하면 {VOICE_NOTE}(action=\"resume\"), 보내라고 하면 \
                 {VOICE_NOTE}(action=\"send\")를 호출하세요."
            );
            let summary = match target {
                Some(target) => format!("md 기록 대기 ({count}줄) → {target}"),
                None => format!("md 기록 대기 ({count}줄)"),
            };
            return NoteOutcome { recording: Some(stopped()), ..NoteOutcome::new(result, summary) };
        }
        if let Some(note) = &self.paused {
            let text = format!("이미 기록을 멈추고 메모({}줄)를 보관 중입니다.", note.lines.len());
            return NoteOutcome::new(text.clone(), text);
        }
        let text = "기록 중인 메모가 없습니다.";
        NoteOutcome::new(text, text)
    }

    async fn resume(&mut self) -> CoreResult<NoteOutcome> {
        if let Some(note) = &self.active {
            let text = format!("이미 기록 중입니다({}줄).", note.lines.len());
            return Ok(NoteOutcome::new(text.clone(), text));
        }
        let (note, restored) = if let Some(note) = self.paused.take() {
            (note, false)
        } else if let Some(note) = self.cancelled.take() {
            (note, true)
        } else {
            return Err(AppError::bad_request(
                "이어 적거나 복구할 메모가 없습니다. 새로 기록하려면 start를 호출하세요.",
            ));
        };
        if restored {
            note.save().await.map_err(not_written)?;
            self.written = Some(note.path.clone());
        }
        let count = note.lines.len();
        let target = note.target();
        let summary = match &target {
            Some(target) => format!("md 기록 재개 ({count}줄) → {target}"),
            None => format!("md 기록 재개 ({count}줄)"),
        };
        let result = if restored {
            format!("직전에 취소한 메모({count}줄)를 복구해 다시 기록을 이어 갑니다.")
        } else {
            format!("보관 중이던 메모({count}줄)에 이어서 기록을 시작합니다.")
        };
        self.active = Some(note);
        Ok(NoteOutcome { recording: self.recording(), ..NoteOutcome::new(result, summary) })
    }

    fn status(&self) -> NoteOutcome {
        let (label, note) = match (&self.active, &self.paused, &self.undelivered) {
            (Some(note), _, _) => ("기록 중입니다", Some(note)),
            (None, Some(note), _) => ("기록을 멈추고 전송 대기 중입니다", Some(note)),
            (None, None, Some(note)) => ("전송에 실패해 재전송 대기 중입니다", Some(note)),
            (None, None, None) => ("기록 중이 아닙니다", None),
        };
        let Some(note) = note else {
            let text = if self.cancelled.is_some() {
                "기록 중이 아닙니다. 직전에 취소한 메모가 있어 resume으로 복구할 수 있습니다."
            } else {
                "기록 중이 아닙니다. 새로 받아 적으려면 start를 호출하세요."
            };
            return NoteOutcome::new(text, text);
        };
        let head = format!(
            "{label}. 대상: {}, {}줄, 파일: {}",
            note.target().unwrap_or_else(|| "미정".into()),
            note.lines.len(),
            note.file_name()
        );
        let body = format_lines(&note.lines, MAX_STATUS_BODY_BYTES);
        let result = if body.is_empty() {
            format!("{head}\n(아직 기록된 발화가 없습니다)")
        } else {
            format!("{head}\n\n기록된 내용:\n{body}")
        };
        NoteOutcome::new(result, head)
    }

    async fn cancel(&mut self) -> NoteOutcome {
        let was_active = self.active.is_some();
        let Some(note) = self.active.take().or_else(|| self.paused.take()) else {
            let text = "기록 중이거나 대기 중인 메모가 없어 취소할 내용이 없습니다.";
            return NoteOutcome::new(text, text);
        };
        let path = note.path.clone();
        let file_name = note.file_name();
        self.cancelled = Some(note);
        let text = match tokio::fs::remove_file(&path).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                tracing::warn!(%error, path = %path.display(), "could not remove a voice note");
                format!("기록을 멈췄지만 메모 파일 {file_name}은 지우지 못했습니다.")
            }
            _ => "기록을 취소하고 메모 파일을 지웠습니다.".into(),
        };
        NoteOutcome { recording: was_active.then(stopped), ..NoteOutcome::new(text.clone(), text) }
    }

    /// Nothing is given up before the note has a place to go to.
    async fn send(
        &mut self,
        core: &AppState,
        ctx: &LiveContext,
        call: &ToolCall,
    ) -> CoreResult<NoteOutcome> {
        let to_worker = match call.optional("mode").map(|mode| mode.to_lowercase()).as_deref() {
            None | Some("chat") => false,
            Some("worker") => true,
            _ => return Err(AppError::bad_request("mode must be chat or worker")),
        };
        let Some(earlier) =
            self.active.as_ref().or(self.paused.as_ref()).or(self.undelivered.as_ref())
        else {
            return Err(AppError::bad_request(
                "기록된 음성 메모가 없습니다. 시작 전의 대화는 자동으로 보내지 않습니다. \
                 길게 받아 적으려면 먼저 start로 기록을 시작하고, 짧은 지시는 일반 전달 도구로 보내세요.",
            ));
        };
        let (project, node) = wanted(call, earlier);
        let (node, project) = resolve(core, ctx, project.as_deref(), node.as_deref()).await?;
        let choice = AiChoice::of(call);
        if choice.ai.is_some() {
            workers::pick_ai(&node, &core.store.profiles().await?, choice.ai.as_deref())?;
        }

        let mut note = earlier.clone();
        if let Some(extra) = call.optional("extra") {
            add_extra(&mut note.lines, extra);
        }
        if note.lines.is_empty() {
            return Err(AppError::bad_request(
                "보낼 내용이 없습니다. 아직 기록된 사용자 발화가 없으니 내용을 먼저 말해 달라고 하세요.",
            ));
        }
        if let Some(title) = call.optional("title") {
            note.title = Some(one_line(&title));
        }
        note.project = project.as_ref().map(|p| p.name.clone());
        note.node = Some(node.name.clone());
        note.save().await.map_err(not_written)?;
        self.written = Some(note.path.clone());

        let message = format!(
            "[라이브 음성 받아쓰기 메모]\n\
             아래는 사용자가 라이브 음성 통화에서 기록 시작 이후에 말한 내용을 요약 없이 그대로 받아 적은 원문입니다. \
             말버릇·반복·음성 인식 오류는 문맥에 맞게 바로잡고, 끝부분의 '이제 보내줘/전달해줘' 같은 전송 명령이나 \
             기록 확인 발화가 섞여 있으면 무시한 뒤 실제 요청 사항만 정리해 수행하세요.\n\
             (원본 메모 파일: {})\n\n{}",
            note.path.display(),
            note.markdown()
        );
        let place = match &project {
            Some(project) => format!("{} 프로젝트({})", project.name, node.name),
            None => format!("{} 노드", node.name),
        };
        let count = note.lines.len();
        let mut outcome = if to_worker {
            let AiChoice { ai, model, effort } = choice;
            let first = note.lines.first().map(|(_, said)| shorten(said, 60));
            let new = SpawnWorkerRequest {
                title: note.title.clone().or(first).map(|title| format!("음성 메모: {title}")),
                prompt: message,
                ai_profile_id: ai,
                node_id: Some(node.id),
                project_id: project.map(|p| p.id),
                model,
                effort,
                ..Default::default()
            };
            let worker = workers::spawn(core, new).await?;
            ctx.started_workers.lock().unwrap().insert(worker.id.clone());
            NoteOutcome::new(
                format!(
                    "메모 원문 {count}줄로 {place}에서 워커를 시작했습니다 (ID {}). 끝나면 결과가 자동으로 \
                     전달됩니다.",
                    worker.id
                ),
                format!("{place}에서 메모로 워커 시작"),
            )
        } else {
            let file = note.file_name();
            self.sending.insert(call.id.clone(), note);
            NoteOutcome {
                dispatch: Some(Dispatch {
                    node_id: node.id,
                    target: project.as_ref().map(|p| p.name.clone()),
                    project_id: project.map(|p| p.id),
                    message,
                    choice,
                    file,
                }),
                ..NoteOutcome::new(
                    format!(
                        "메모 원문 {count}줄을 {place} 채팅으로 보내고 있습니다. 보냈다고 짧게 말하고, 답은 \
                         나중에 자동으로 전달되니 기다리지 말고 대화를 이어 가세요."
                    ),
                    format!("{place}에 메모 전송"),
                )
            }
        };
        outcome.recording = self.active.take().map(|_| stopped());
        self.paused = None;
        self.undelivered = None;
        Ok(outcome)
    }
}

fn format_lines(lines: &[Line], max_bytes: usize) -> String {
    let mut out = String::new();
    for (i, (time, said)) in lines.iter().enumerate() {
        let entry = format!("{}. [{time}] {said}\n", i + 1);
        if out.len() + entry.len() > max_bytes {
            out.push_str("…(이하 생략)\n");
            break;
        }
        out.push_str(&entry);
    }
    out.trim_end().to_owned()
}

fn clock() -> String {
    chrono::Local::now().format("%H:%M:%S").to_string()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn stopped() -> LiveServerMsg {
    LiveServerMsg::NoteRecording { active: false, target: None }
}

fn not_written(error: std::io::Error) -> AppError {
    AppError::bad_request(format!("메모 파일을 저장하지 못했습니다: {error}"))
}

/// Models like to repeat what was just said, which is there already.
fn add_extra(lines: &mut Vec<Line>, extra: String) {
    let key = plain_key(&extra);
    if !lines.last().is_some_and(|(_, said)| plain_key(said).contains(&key)) {
        lines.push((clock(), extra));
    }
}

/// The project and node asked for now, or else those of the note.
fn wanted(call: &ToolCall, note: &Note) -> (Option<String>, Option<String>) {
    let (project, node) = (call.optional("project"), call.optional("node"));
    let (old_project, old_node) = (note.project.clone(), note.node.clone());
    // The node of one project says nothing about where another one is.
    let old_node = old_node.filter(|_| project.is_none() || old_project.is_none());
    (project.or(old_project), node.or(old_node))
}

/// Where a note goes. The open project is only meant if none was named.
async fn resolve(
    core: &Core,
    ctx: &LiveContext,
    project: Option<&str>,
    node: Option<&str>,
) -> CoreResult<(Node, Option<Project>)> {
    let nodes = core.store.nodes().await?;
    let projects = core.store.projects().await?;
    let chosen = computer_node(&nodes, ctx, node)?;
    let project = match project {
        Some(wanted) => Some(find_project(&projects, Some(&chosen.id), wanted)?),
        None => ctx
            .active_project_id
            .as_deref()
            .and_then(|id| projects.iter().find(|p| p.id == id && p.node_id == chosen.id)),
    };
    let node = project.and_then(|p| nodes.iter().find(|n| n.id == p.node_id)).unwrap_or(chosen);
    Ok((node.clone(), project.cloned()))
}
