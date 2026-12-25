import { useEffect, useId, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { usePreferences } from "../preferences";
import type { System } from "../systems";
import type { AiProfile, Node, Project, TaskColumn, TaskItem } from "../types";
import { columnOf, type Tasks } from "../useTasks";
import { ProviderLogo } from "./ProviderLogo";
import { BUTTON, Labeled, LoadError, OutcomeText, PRIMARY, useJob } from "./SettingsParts";
import { NodeOptions } from "./TransferSettings";

const COLUMNS = [
  { id: "todo", label: "할 일", color: "var(--color-muted)" },
  { id: "running", label: "진행 중", color: "var(--color-shell)" },
  { id: "review", label: "확인 필요", color: "#e0b25c" },
  { id: "done", label: "완료", color: "#6fa3d8" },
] as const satisfies readonly { id: TaskColumn; label: string; color: string }[];

const FIELD =
  "w-full rounded-lg border border-line bg-ink px-3 py-2 placeholder:text-muted disabled:opacity-50";
const ICON =
  "grid size-6 place-items-center rounded-md text-muted hover:bg-line hover:text-text disabled:opacity-30 disabled:hover:bg-transparent";

interface Props {
  tasks: Tasks;
  systems: System[];
  projects: Project[];
  online: boolean;
  onBack: () => void;
}

export function TasksView({ tasks, systems, projects, online, onBack }: Props) {
  const { list, error, busy, reload } = tasks;
  /** Only this server's tasks; null for all. */
  const [filter, setFilter] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const [confirmingClear, setConfirmingClear] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [failure, setFailure] = useState("");
  /** A moved card is drawn anew in its next column, where it takes the focus back. */
  const moved = useRef<string>(undefined);

  const nodes = systems.map((s) => s.node);
  // The server may have been deleted since.
  const chosen = nodes.find((n) => n.id === filter);
  const profiles = systems.flatMap((s) => (s.sun ? [s.sun, ...s.planets] : s.planets));
  const visible = (list ?? [])
    .filter((t) => !chosen || t.node_id === chosen.id)
    .sort((a, b) => (b.created_at ?? "").localeCompare(a.created_at ?? ""));

  const attempt = (what: string, job: Promise<void>) => {
    setFailure("");
    job.catch((e: Error) => setFailure(`${what} 못했습니다: ${e.message}`));
  };

  useEffect(() => {
    setConfirmingClear(false);
  }, [filter, visible.length === 0]);

  const clearVisible = () => {
    const ids = visible.map((t) => t.id);
    if (ids.length === 0) return;
    setConfirmingClear(false);
    setClearing(true);
    attempt(
      "작업을 모두 삭제하지",
      tasks.removeMany(ids).finally(() => setClearing(false)),
    );
  };

  return (
    <section aria-label="작업 보드" className="absolute inset-0 flex flex-col bg-ink">
      <header className="flex flex-wrap items-center gap-x-3 gap-y-2 border-b border-line px-3 py-2">
        <button
          type="button"
          autoFocus
          onClick={onBack}
          title="Esc"
          className="shrink-0 rounded-md px-2 py-1 text-muted hover:bg-raised hover:text-text"
        >
          ← 허브로
        </button>
        <h1 className="text-sm font-semibold">작업 보드</h1>
        {list && <span className="text-xs text-muted tabular-nums">총 {visible.length}개</span>}
        <div role="group" aria-label="서버 필터" className="flex min-w-0 flex-wrap gap-1.5">
          <Pill label="전체" pressed={!chosen} onClick={() => setFilter(null)} />
          {nodes.map((n) => (
            <Pill
              key={n.id}
              label={n.name}
              color={n.accent_color}
              pressed={n === chosen}
              onClick={() => setFilter(n.id)}
            />
          ))}
        </div>
        <div className="ml-auto flex items-center gap-2">
          {confirmingClear ? (
            <div className="flex items-center gap-1.5 text-xs">
              <span className="text-muted">
                {chosen ? `${chosen.name} ` : ""}
                {visible.length}개 모두 삭제할까요?
              </span>
              <button
                type="button"
                autoFocus
                onClick={() => setConfirmingClear(false)}
                className={BUTTON}
              >
                취소
              </button>
              <button
                type="button"
                disabled={!online || clearing}
                onClick={clearVisible}
                className={`${BUTTON} text-danger`}
              >
                삭제
              </button>
            </div>
          ) : (
            <button
              type="button"
              disabled={!online || visible.length === 0 || clearing}
              onClick={() => setConfirmingClear(true)}
              className={`${BUTTON} text-muted hover:text-danger`}
            >
              {clearing ? "삭제 중…" : "모두 삭제"}
            </button>
          )}
          <button
            type="button"
            disabled={!online}
            onClick={() => setCreating(true)}
            className={PRIMARY}
          >
            + 새 작업
          </button>
        </div>
      </header>

      {error && <LoadError what="작업을" error={error} onRetry={() => void reload()} />}
      {failure && (
        <div role="alert" className="flex items-center gap-3 px-4 py-2">
          <p className="selectable min-w-0 flex-1 break-words text-danger">{failure}</p>
          <button type="button" onClick={() => setFailure("")} className={BUTTON}>
            닫기
          </button>
        </div>
      )}

      <div className="min-h-0 flex-1 overflow-x-auto p-3">
        <div className="grid h-full min-w-[820px] grid-cols-4 gap-3">
          {COLUMNS.map((column, index) => {
            const cards = visible.filter((t) => columnOf(t) === column.id);
            return (
              <section
                key={column.id}
                aria-label={column.label}
                className="flex min-h-0 flex-col rounded-xl border border-line bg-panel"
              >
                <h2 className="flex items-center gap-2 px-3 py-2.5 font-semibold">
                  <span aria-hidden className="size-2 rounded-full" style={{ background: column.color }} />
                  {column.label}
                  <span className="ml-auto text-xs font-normal text-muted tabular-nums">{cards.length}</span>
                </h2>
                <ul className="min-h-0 flex-1 space-y-2 overflow-y-auto px-2 pb-2">
                  {cards.map((task) => (
                    <TaskCard
                      key={task.id}
                      task={task}
                      node={nodes.find((n) => n.id === task.node_id)}
                      profile={profiles.find((p) => p.id === task.ai_profile_id)}
                      project={projects.find((p) => p.id === task.project_id)}
                      previous={COLUMNS[index - 1]}
                      next={COLUMNS[index + 1]}
                      disabled={!online || busy.has(task.id)}
                      takesFocus={() => {
                        if (moved.current !== task.id) return false;
                        moved.current = undefined;
                        return true;
                      }}
                      onMove={(status) => {
                        moved.current = task.id;
                        attempt("작업을 옮기지", tasks.move(task.id, status));
                      }}
                      onDelete={() => attempt("작업을 삭제하지", tasks.remove(task.id))}
                    />
                  ))}
                  {cards.length === 0 && (
                    <li className="px-2 py-6 text-center text-xs text-muted">
                      {list ? "작업 없음" : error ? "—" : online ? "불러오는 중…" : "서버에 연결되면 표시됩니다."}
                    </li>
                  )}
                </ul>
              </section>
            );
          })}
        </div>
      </div>

      {creating && (
        <TaskModal
          systems={systems}
          projects={projects}
          defaultNodeId={chosen?.id}
          online={online}
          onCreate={async (request) => {
            await tasks.create(request);
            // The new card must not be hidden by the filter.
            if (chosen && chosen.id !== request.node_id) setFilter(null);
          }}
          onClose={() => setCreating(false)}
        />
      )}
    </section>
  );
}

interface PillProps {
  label: string;
  color?: string;
  pressed: boolean;
  onClick: () => void;
}

function Pill({ label, color, pressed, onClick }: PillProps) {
  return (
    <button
      type="button"
      aria-pressed={pressed}
      onClick={onClick}
      className="flex max-w-40 items-center gap-1.5 rounded-full border border-line px-2.5 text-xs leading-5.5 text-muted hover:text-text aria-pressed:border-shell aria-pressed:text-text"
    >
      {color && <span aria-hidden className="size-1.5 shrink-0 rounded-full" style={{ background: color }} />}
      <span className="truncate">{label}</span>
    </button>
  );
}

type Column = (typeof COLUMNS)[number];

interface CardProps {
  task: TaskItem;
  node?: Node;
  profile?: AiProfile;
  project?: Project;
  previous?: Column;
  next?: Column;
  disabled: boolean;
  /** Asked once, when the card appears. */
  takesFocus: () => boolean;
  onMove: (status: TaskColumn) => void;
  onDelete: () => void;
}

function TaskCard(props: CardProps) {
  const { task, node, profile, project, previous, next, disabled, takesFocus, onMove, onDelete } = props;
  const [confirming, setConfirming] = useState(false);
  const card = useRef<HTMLLIElement>(null);
  useEffect(() => {
    if (takesFocus()) card.current?.focus();
  }, []);
  const preview = task.summary || task.prompt;
  const color = profile?.color ?? "var(--color-muted)";

  return (
    <li
      ref={card}
      tabIndex={-1}
      aria-label={task.title}
      className="rounded-lg border border-line bg-raised p-2.5"
    >
      <p className="line-clamp-2 font-medium break-words" title={task.title}>
        {task.title}
      </p>
      {preview && (
        <p className="mt-0.5 line-clamp-2 text-xs break-words text-muted" title={preview}>
          {preview}
        </p>
      )}
      <div className="mt-2 flex flex-wrap gap-1.5 text-[11px] leading-4.5">
        <span className="flex max-w-full items-center gap-1 rounded-sm border border-line px-1.5 text-muted">
          <span
            aria-hidden
            className="size-1.5 shrink-0 rounded-full"
            style={{ background: node?.accent_color ?? "var(--color-muted)" }}
          />
          <span className="truncate">{node?.name ?? "알 수 없는 서버"}</span>
        </span>
        <span
          className="flex max-w-full items-center gap-1 rounded-sm border px-1.5"
          style={{
            color,
            borderColor: `color-mix(in srgb, ${color} 45%, transparent)`,
            background: `color-mix(in srgb, ${color} 12%, transparent)`,
          }}
        >
          <ProviderLogo
            provider={profile?.provider}
            id={task.ai_profile_id}
            name={profile?.name}
            size={13}
          />
          <span className="truncate">{profile?.name ?? "알 수 없는 AI"}</span>
        </span>
        {project && <span className="max-w-full truncate text-muted">{project.name}</span>}
      </div>
      {confirming ? (
        <div className="mt-2 flex items-center justify-end gap-1.5 text-xs">
          <span className="mr-auto">삭제할까요?</span>
          <button type="button" autoFocus onClick={() => setConfirming(false)} className="rounded-md px-2 py-0.5 hover:bg-line">
            취소
          </button>
          <button
            type="button"
            disabled={disabled}
            onClick={() => {
              setConfirming(false);
              onDelete();
            }}
            className="rounded-md px-2 py-0.5 text-danger hover:bg-line disabled:opacity-40"
          >
            삭제
          </button>
        </div>
      ) : (
        <div className="mt-1.5 flex items-center gap-1">
          <MoveButton arrow="←" title={task.title} to={previous} disabled={disabled} onMove={onMove} />
          <MoveButton arrow="→" title={task.title} to={next} disabled={disabled} onMove={onMove} />
          <button
            type="button"
            disabled={disabled}
            aria-label={`${task.title} 삭제`}
            title="삭제"
            onClick={() => setConfirming(true)}
            className={`${ICON} ml-auto hover:text-danger`}
          >
            ×
          </button>
        </div>
      )}
    </li>
  );
}

interface MoveProps {
  arrow: string;
  title: string;
  to?: Column;
  disabled: boolean;
  onMove: (status: TaskColumn) => void;
}

function MoveButton({ arrow, title, to, disabled, onMove }: MoveProps) {
  if (!to) return null;
  return (
    <button
      type="button"
      disabled={disabled}
      aria-label={`${title}: ${to.label}(으)로 이동`}
      title={`${to.label}(으)로 이동`}
      onClick={() => onMove(to.id)}
      className={ICON}
    >
      {arrow}
    </button>
  );
}

interface ModalProps {
  systems: System[];
  projects: Project[];
  /** Chosen at first; the default server when omitted. */
  defaultNodeId?: string;
  online: boolean;
  onCreate: Tasks["create"];
  onClose: () => void;
}

function TaskModal({ systems, projects, defaultNodeId, online, onCreate, onClose }: ModalProps) {
  const { defaultHostId } = usePreferences();
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const [title, setTitle] = useState("");
  const [prompt, setPrompt] = useState("");
  const [nodeId, setNodeId] = useState(defaultNodeId || defaultHostId);
  const [profileId, setProfileId] = useState("");
  const [projectId, setProjectId] = useState("");
  const { working, outcome, run } = useJob<"create">();

  // The Main Host comes first. What was chosen may not exist on another server.
  const system = systems.find((s) => s.node.id === nodeId) ?? systems[0];
  const ais = system ? (system.sun ? [system.sun, ...system.planets] : system.planets) : [];
  const profile = ais.find((p) => p.id === profileId) ?? ais[0];
  const folders = projects.filter((p) => p.node_id === system?.node.id);
  const project = folders.find((p) => p.id === projectId);
  const ready = Boolean(online && title.trim() && prompt.trim() && profile) && !working;

  // A native modal dialog traps focus and makes the rest of the window inert.
  useEffect(() => {
    const el = dialog.current!;
    if (!el.open) el.showModal();
  }, []);

  const close = () => {
    if (!working) onClose();
  };
  const submit = () => {
    if (!ready || !system || !profile) return;
    void run("create", async () => {
      await onCreate({
        title: title.trim(),
        prompt: prompt.trim(),
        node_id: system.node.id,
        ai_profile_id: profile.id,
        project_id: project?.id,
      });
      onClose();
    });
  };
  const onKeyDown = (e: KeyboardEvent) => {
    // Nothing typed here may reach the window's own shortcuts.
    e.stopPropagation();
    const composing = e.nativeEvent.isComposing || e.keyCode === 229;
    if (e.key === "Escape") {
      e.preventDefault();
      if (!composing) close();
    } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && !composing) {
      e.preventDefault();
      submit();
    }
  };

  return (
    <dialog
      ref={dialog}
      aria-labelledby={titleId}
      className="modal"
      onKeyDown={onKeyDown}
      onCancel={(e) => {
        e.preventDefault();
        close();
      }}
      onPointerDown={(e) => {
        if (e.target === e.currentTarget) close();
      }}
    >
      <form
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          submit();
        }}
      >
        <h2 id={titleId} className="px-5 pt-4 pb-1 text-[15px] font-semibold">
          새 작업 추가
        </h2>
        <div className="space-y-3 px-5 py-3">
          <Labeled label="제목">
            {(id) => (
              <input
                id={id}
                autoFocus
                value={title}
                onChange={(e) => setTitle(e.target.value)}
                placeholder="예: 로그인 오류 수정"
                className={FIELD}
              />
            )}
          </Labeled>
          <Labeled label="상세 내용">
            {(id) => (
              <textarea
                id={id}
                rows={5}
                value={prompt}
                onChange={(e) => setPrompt(e.target.value)}
                placeholder="AI에게 시킬 일을 적으세요"
                className={`${FIELD} block resize-none`}
              />
            )}
          </Labeled>
          <div className="grid grid-cols-2 gap-3">
            <Labeled label="담당 서버">
              {(id) => (
                <select
                  id={id}
                  value={system?.node.id ?? ""}
                  onChange={(e) => setNodeId(e.target.value)}
                  className={FIELD}
                >
                  <NodeOptions nodes={systems.map((s) => s.node)} />
                </select>
              )}
            </Labeled>
            <Labeled label="담당 AI">
              {(id) => (
                <select
                  id={id}
                  value={profile?.id ?? ""}
                  disabled={ais.length === 0}
                  onChange={(e) => setProfileId(e.target.value)}
                  className={FIELD}
                >
                  {ais.length === 0 && <option value="">이 서버에 AI가 없습니다</option>}
                  {ais.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name}
                    </option>
                  ))}
                </select>
              )}
            </Labeled>
          </div>
          <Labeled label="연결 프로젝트 (선택)">
            {(id) => (
              <select
                id={id}
                value={project?.id ?? ""}
                onChange={(e) => setProjectId(e.target.value)}
                className={FIELD}
              >
                <option value="">지정 안 함</option>
                {folders.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                  </option>
                ))}
              </select>
            )}
          </Labeled>
        </div>
        <footer className="flex items-center gap-3 border-t border-line px-5 py-3">
          <OutcomeText outcome={outcome} className="min-w-0 flex-1" />
          <button type="button" disabled={working !== undefined} onClick={close} className={BUTTON}>
            취소
          </button>
          <button type="submit" disabled={!ready} className={PRIMARY}>
            {working ? "추가 중…" : "추가"}
          </button>
        </footer>
      </form>
    </dialog>
  );
}
