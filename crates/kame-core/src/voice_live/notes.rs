//! Writes down what the user says in a live call, word for word, and hands it
//! to the AI of a project. The live model only says when, so that a long
//! request does not get lost in its summary.

use super::*;
use std::path::PathBuf;

/// How much is kept of what was said while nothing was being recorded.
const MAX_UNRECORDED_BYTES: usize = 64 * 1024;
/// What the user has to hear once recording begins.
pub(super) const NOTE_STARTED: &str = "네, md 파일로 기록 시작합니다.";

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
        let undecided = "지정 안 함";
        let mut text = format!(
            "# {}\n\n- 기록 시작: {}\n- 대상 프로젝트: {}\n- 대상 노드: {}\n\n## 사용자 발화 원문\n\n",
            self.title.as_deref().unwrap_or("라이브 음성 메모"),
            self.created_at,
            self.project.as_deref().unwrap_or(undecided),
            self.node.as_deref().unwrap_or(undecided),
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
}

impl Dispatch {
    /// Runs apart from the session, like any other tool.
    pub(super) fn start(
        self,
        core: &AppState,
        call: ToolCall,
        finished: mpsc::UnboundedSender<(ToolCall, ToolResult)>,
    ) {
        let core = core.clone();
        tokio::spawn(async move {
            let Self { node_id, project_id, message, choice, file } = self;
            let result = ask_node(&core, &node_id, project_id, message, choice).await;
            let result = result.map_err(|error| {
                format!("{} (메모 {file}은 남아 있어 다시 보낼 수 있습니다)", error.message)
            });
            let _ = finished.send((call, result));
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
    pub dispatch: Option<Dispatch>,
}

impl NoteOutcome {
    fn new(result: impl Into<String>, summary: impl Into<String>) -> Self {
        Self { result: Ok(result.into()), summary: summary.into(), recording: None, dispatch: None }
    }
}

#[derive(Default)]
pub(super) struct VoiceNoteRecorder {
    active: Option<Note>,
    /// What was said in this call without being recorded or sent, as the user may
    /// only ask for it to be written down afterwards.
    unrecorded_user_turns: VecDeque<Line>,
    /// Notes that a chat has yet to answer, by the id of their call.
    sending: HashMap<String, Note>,
    /// The last note that could not be delivered, for another try.
    undelivered: Option<Note>,
}

impl VoiceNoteRecorder {
    /// What a client is told that does not know about the recording yet.
    pub(super) fn recording(&self) -> Option<LiveServerMsg> {
        let note = self.active.as_ref()?;
        Some(LiveServerMsg::NoteRecording { active: true, target: note.target() })
    }

    /// For a model that takes over the call.
    pub(super) fn reminder(&self) -> Option<String> {
        let note = self.active.as_ref()?;
        let target = note.target().unwrap_or_else(|| "미정".into());
        Some(format!(
            "\n\n[음성 메모 기록 중] 이어받는 지금 사용자의 말을 md 파일로 기록하고 있다(대상: {target}). \
             시작 안내를 반복하지 말고 짧게 맞장구치며 듣다가, 사용자가 보내라고 하면 \
             {VOICE_NOTE}(action=\"send\")를 호출한다."
        ))
    }

    /// Takes down something the user said or typed.
    pub(super) async fn heard(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() || text.starts_with(INTERACTION_TAG) {
            return;
        }
        let line = (clock(), text.to_owned());
        if let Some(note) = &mut self.active {
            note.lines.push(line);
            if let Err(error) = note.save().await {
                tracing::warn!(%error, path = %note.path.display(), "could not write a voice note");
            }
            return;
        }
        let turns = &mut self.unrecorded_user_turns;
        turns.push_back(line);
        while turns.len() > 1
            && turns.iter().map(|(_, said)| said.len()).sum::<usize>() > MAX_UNRECORDED_BYTES
        {
            turns.pop_front();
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
        let optional = |name: &str| {
            let value = call.arguments[name].as_str().map(str::trim).filter(|v| !v.is_empty());
            value.map(str::to_owned)
        };
        let outcome = match optional("action").map(|action| action.to_lowercase()).as_deref() {
            Some("start") => self.start(core, ctx, &optional).await,
            Some("send") => self.send(core, ctx, &call.id, &optional).await,
            Some("cancel") => Ok(self.cancel().await),
            Some("status") => Ok(self.status()),
            _ => Err(AppError::bad_request("action must be one of: start, send, cancel, status")),
        };
        outcome.unwrap_or_else(|AppError { message, .. }| NoteOutcome {
            result: Err(message.clone()),
            summary: message,
            recording: None,
            dispatch: None,
        })
    }

    async fn start(
        &mut self,
        core: &AppState,
        ctx: &LiveContext,
        optional: &impl Fn(&str) -> Option<String>,
    ) -> CoreResult<NoteOutcome> {
        let mut note = self.active.clone().unwrap_or_else(|| Note::new(core));
        if let Some(title) = optional("title") {
            note.title = Some(one_line(&title));
        }
        let mut unknown = None;
        if optional("project").is_some() || optional("node").is_some() {
            let (project, node) = wanted(optional, Some(&note));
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
        if let Some(extra) = optional("extra") {
            add_extra(&mut note.lines, extra);
        }
        note.save().await.map_err(not_written)?;
        let mut result = format!(
            "기록을 시작했습니다. 지금 바로 사용자에게 \"{NOTE_STARTED}\"라고 또렷이 말하세요. 그 뒤로는 \
             \"네, 계속 말씀하세요\"처럼 짧게만 맞장구치며 듣고, 내용을 요약하거나 다른 도구로 실행하지 \
             마세요. 사용자가 보내라고 하면 {VOICE_NOTE}(action=\"send\")를 호출하세요."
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
        Ok(NoteOutcome { recording: self.recording(), ..NoteOutcome::new(result, summary) })
    }

    fn status(&self) -> NoteOutcome {
        let text = match &self.active {
            Some(note) => format!(
                "기록 중입니다. 대상: {}, {}줄, 파일: {}",
                note.target().unwrap_or_else(|| "미정".into()),
                note.lines.len(),
                note.file_name()
            ),
            None => format!(
                "기록 중이 아닙니다. 기록하지 않은 이번 통화의 사용자 발화 {}개는 send로 바로 보낼 수 있습니다.",
                self.unrecorded_user_turns.len()
            ),
        };
        NoteOutcome::new(text.clone(), text)
    }

    async fn cancel(&mut self) -> NoteOutcome {
        let Some(note) = self.active.take() else {
            let text = "기록 중이 아니어서 취소할 메모가 없습니다.";
            return NoteOutcome::new(text, text);
        };
        let text = match tokio::fs::remove_file(&note.path).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                tracing::warn!(%error, path = %note.path.display(), "could not remove a voice note");
                format!("기록을 멈췄지만 메모 파일 {}은 지우지 못했습니다.", note.file_name())
            }
            _ => "기록을 취소하고 메모 파일을 지웠습니다.".into(),
        };
        NoteOutcome { recording: Some(stopped()), ..NoteOutcome::new(text.clone(), text) }
    }

    /// Nothing is given up before the note has a place to go to.
    async fn send(
        &mut self,
        core: &AppState,
        ctx: &LiveContext,
        call_id: &str,
        optional: &impl Fn(&str) -> Option<String>,
    ) -> CoreResult<NoteOutcome> {
        let to_worker = match optional("mode").map(|mode| mode.to_lowercase()).as_deref() {
            None | Some("chat") => false,
            Some("worker") => true,
            _ => return Err(AppError::bad_request("mode must be chat or worker")),
        };
        let earlier = self.active.as_ref().or(self.undelivered.as_ref());
        let (project, node) = wanted(optional, earlier);
        let (node, project) = resolve(core, ctx, project.as_deref(), node.as_deref()).await?;
        let choice = AiChoice::of(optional);
        if choice.ai.is_some() {
            workers::pick_ai(&node, &core.store.profiles().await?, choice.ai.as_deref())?;
        }

        let mut note = earlier.cloned().unwrap_or_else(|| Note::new(core));
        if self.active.is_none() {
            note.lines.extend(self.unrecorded_user_turns.iter().cloned());
        }
        if let Some(extra) = optional("extra") {
            add_extra(&mut note.lines, extra);
        }
        if note.lines.is_empty() {
            return Err(AppError::bad_request(
                "보낼 내용이 없습니다. 아직 기록된 사용자 발화가 없으니 내용을 먼저 말해 달라고 하세요.",
            ));
        }
        if let Some(title) = optional("title") {
            note.title = Some(one_line(&title));
        }
        note.project = project.as_ref().map(|p| p.name.clone());
        note.node = Some(node.name.clone());
        note.save().await.map_err(not_written)?;

        let message = format!(
            "[라이브 음성 받아쓰기 메모]\n\
             아래는 사용자가 라이브 음성 통화에서 말한 내용을 요약 없이 그대로 받아 적은 원문입니다. \
             말버릇·반복·음성 인식 오류는 문맥에 맞게 바로잡아 요청 사항을 정리한 뒤 수행하세요.\n\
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
            self.sending.insert(call_id.to_owned(), note);
            NoteOutcome {
                dispatch: Some(Dispatch {
                    node_id: node.id,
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
        self.undelivered = None;
        self.unrecorded_user_turns.clear();
        Ok(outcome)
    }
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
fn wanted(
    optional: &impl Fn(&str) -> Option<String>,
    note: Option<&Note>,
) -> (Option<String>, Option<String>) {
    let (project, node) = (optional("project"), optional("node"));
    let (old_project, old_node) =
        note.map_or((None, None), |note| (note.project.clone(), note.node.clone()));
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
