import {
  useEffect,
  useId,
  useRef,
  useState,
  type FormEvent,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { api } from "../api";
import { baseName, joinPath, nameProblem, trimPath } from "../paths";
import {
  OS_NAMES,
  hasGui,
  type AiProfile,
  type CreateProjectRequest,
  type DiscoveredProject,
  type Node,
  type Project,
} from "../types";
import { isOffered } from "../systems";
import { Badge } from "./Badge";
import { FolderBrowser, GitBadge } from "./FolderBrowser";
import { FolderIcon } from "./Icons";
import { Switch } from "./SettingsParts";

interface Props {
  nodes: Node[];
  /** Chosen at first; the Main Host when omitted. */
  initialNodeId?: string;
  profiles: AiProfile[];
  /** Those added already, which cannot be added again. */
  projects: Project[];
  onCreate: (request: CreateProjectRequest) => Promise<void>;
  onClose: () => void;
}

type Mode = "existing" | "new";

/** A folder means nothing without its server, so choosing another server drops it. */
interface Folder {
  nodeId: string;
  path: string;
  isGit?: boolean;
}

const MODES: { value: Mode; label: string }[] = [
  { value: "existing", label: "기존 프로젝트 연결" },
  { value: "new", label: "새 프로젝트 만들기" },
];
export const SUBMIT_KEY = /Mac|iP/.test(navigator.platform) ? "⌘↵" : "Ctrl ↵";
export const FIELD = "w-full rounded-lg border border-line bg-ink px-3 py-2 placeholder:text-muted";
export const SMALL_BUTTON =
  "shrink-0 rounded-md border border-line px-2.5 text-xs leading-6 hover:bg-line aria-expanded:bg-line";

export function ProjectModal(props: Props) {
  const { nodes, initialNodeId, projects, onCreate, onClose } = props;
  const dialog = useRef<HTMLDialogElement>(null);
  const newNameInput = useRef<HTMLInputElement>(null);
  const titleId = useId();
  const [mode, setMode] = useState<Mode>("existing");
  // Undefined until chosen, so the default follows the list of servers.
  const [chosenNode, setChosenNode] = useState<string>();
  const [chosenProfile, setChosenProfile] = useState<string>();
  const [picked, setPicked] = useState<Folder>();
  const [browsing, setBrowsing] = useState(false);
  const [name, setName] = useState("");
  const [parentFolder, setParentFolder] = useState<Folder>();
  const [choosingParent, setChoosingParent] = useState(true);
  const [newName, setNewName] = useState("");
  const [initGit, setInitGit] = useState(true);
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);

  const node =
    nodes.find((n) => n.id === chosenNode) ??
    nodes.find((n) => n.id === initialNodeId) ??
    nodes.find((n) => n.is_main_host);
  const nodeId = node?.id;
  // The AIs on the chosen server first.
  const profiles = props.profiles
    .filter(isOffered)
    .sort((a, b) => Number(b.default_node_id === nodeId) - Number(a.default_node_id === nodeId));
  const profile =
    profiles.find((p) => p.id === chosenProfile) ??
    profiles.find((p) => p.id === node?.primary_ai_profile_id && p.default_node_id === nodeId) ??
    profiles[0];

  const added = new Set(
    projects.filter((p) => p.node_id === nodeId).map((p) => trimPath(p.root_path)),
  );
  const isAdded = (path: string) => added.has(trimPath(path));

  const folder = picked?.nodeId === nodeId ? picked : undefined;
  const parent = parentFolder?.nodeId === nodeId ? parentFolder : undefined;
  const folderName = newName.trim();
  const newPath = parent && folderName ? joinPath(parent.path, folderName) : "";
  const path = mode === "existing" ? (folder?.path ?? "") : newPath;
  const finalName = mode === "existing" ? name.trim() || baseName(path) : folderName;
  const problem =
    (mode === "new" && nameProblem(folderName)) ||
    (path && isAdded(path) ? "이미 추가된 프로젝트입니다." : "");
  const ready = Boolean(nodeId && path && finalName && !problem) && !saving;

  // A native modal dialog traps focus and makes the rest of the window inert.
  useEffect(() => {
    const el = dialog.current!;
    if (!el.open) el.showModal();
    el.querySelector<HTMLInputElement>("input:checked")?.focus();
  }, []);

  const submit = async () => {
    if (!ready) return;
    setSaving(true);
    setError("");
    const common = {
      name: finalName,
      root_path: path,
      node_id: nodeId,
      default_ai_profile_id: profile?.id,
    };
    try {
      await onCreate(
        mode === "new"
          ? { ...common, kind: initGit ? "git" : "folder", create_dir: true, init_git: initGit }
          : // The server looks for itself when this is not known.
            { ...common, kind: folder?.isGit === undefined ? undefined : folder.isGit ? "git" : "folder" },
      );
      onClose();
    } catch (e) {
      setError((e as Error).message);
      setSaving(false);
    }
  };

  const onKeyDown = (e: KeyboardEvent) => {
    // Nothing typed here may reach the window's own shortcuts.
    e.stopPropagation();
    const composing = e.nativeEvent.isComposing || e.keyCode === 229;
    if (e.key === "Escape") {
      if (e.defaultPrevented) return;
      e.preventDefault();
      if (!composing && !saving) onClose();
    } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && !composing) {
      e.preventDefault();
      void submit();
    }
  };

  const pick = (next: Folder) => {
    // A name typed for another folder would be wrong for this one.
    if (next.path !== folder?.path) setName("");
    setPicked(next);
    setError("");
  };

  return (
    <dialog
      ref={dialog}
      aria-labelledby={titleId}
      className="modal modal-wide"
      onKeyDown={onKeyDown}
      onCancel={(e) => {
        e.preventDefault();
        if (!saving) onClose();
      }}
      onPointerDown={(e) => {
        if (e.target === e.currentTarget && !saving) onClose();
      }}
    >
      <form
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          void submit();
        }}
      >
        <header className="flex items-center justify-between px-5 pt-4 pb-1">
          <h2 id={titleId} className="text-[15px] font-semibold">
            프로젝트 추가
          </h2>
          <button
            type="button"
            aria-label="닫기"
            title="닫기 (Esc)"
            disabled={saving}
            onClick={onClose}
            className="grid size-7 place-items-center rounded-md text-base text-muted hover:bg-line hover:text-text"
          >
            ×
          </button>
        </header>

        {/* Outside the scrolling part, which would cut off the open lists. */}
        <div className="space-y-4 px-5 pt-3">
          <div
            role="radiogroup"
            aria-label="추가 방법"
            className="flex gap-1 rounded-lg border border-line bg-ink p-1"
          >
            {MODES.map((m) => (
              <label
                key={m.value}
                className="flex-1 cursor-pointer rounded-md py-1 text-center text-muted hover:text-text has-checked:bg-line has-checked:font-semibold has-checked:text-text has-focus-visible:outline-2 has-focus-visible:outline-shell"
              >
                <input
                  type="radio"
                  name="mode"
                  className="sr-only"
                  disabled={saving}
                  checked={mode === m.value}
                  onChange={() => {
                    setMode(m.value);
                    setError("");
                  }}
                />
                {m.label}
              </label>
            ))}
          </div>
          <div className="grid grid-cols-2 gap-3">
            <Field label="실행 위치">
              {(id) => (
                <Select
                  id={id}
                  value={nodeId ?? ""}
                  onChange={(next) => {
                    if (next === nodeId) return;
                    setChosenNode(next);
                    // Its own AI is the better default there.
                    setChosenProfile(undefined);
                    setChoosingParent(true);
                    setError("");
                  }}
                  empty="등록된 노드가 없습니다"
                  options={[...nodes]
                    .sort((a, b) => Number(b.is_main_host) - Number(a.is_main_host))
                    .map((n) => ({
                      value: n.id,
                      text: n.name,
                      label: <NodeLabel node={n} />,
                    }))}
                />
              )}
            </Field>
            <Field label="연결된 에이전트">
              {(id) => (
                <Select
                  id={id}
                  value={profile?.id ?? ""}
                  onChange={setChosenProfile}
                  empty="등록된 에이전트가 없습니다"
                  options={profiles.map((p) => ({
                    value: p.id,
                    text: p.name,
                    label: (
                      <>
                        <span className="size-2.5 shrink-0 rounded-full" style={{ background: p.color }} />
                        <span className="truncate">{p.name}</span>
                        <span className="ml-auto shrink-0">
                          <Badge backend={p.backend_type} color={p.color} />
                        </span>
                      </>
                    ),
                  }))}
                />
              )}
            </Field>
          </div>
        </div>

        <div className="max-h-[calc(100vh-300px)] space-y-4 overflow-y-auto px-5 py-4">
          {mode === "existing" ? (
            <>
              <section>
                <div className="mb-1.5 flex items-center justify-between gap-3">
                  <h3 className="text-xs text-muted">
                    {browsing ? "폴더에서 선택" : "이 서버에서 찾은 프로젝트"}
                  </h3>
                  <button
                    type="button"
                    aria-expanded={browsing}
                    disabled={!nodeId}
                    onClick={() => setBrowsing(!browsing)}
                    className={SMALL_BUTTON}
                  >
                    <span className="flex items-center gap-1.5">
                      <FolderIcon size={14} /> 폴더 탐색기
                    </span>
                  </button>
                </div>
                {nodeId && browsing && (
                  <FolderBrowser
                    key={nodeId}
                    nodeId={nodeId}
                    initialPath={folder?.path}
                    selectedPath={folder?.path}
                    onSelect={(chosen, isGit) => pick({ nodeId, path: chosen, isGit })}
                  />
                )}
                {nodeId && (
                  // Only hidden, so looking around does not search the server again.
                  <div hidden={browsing}>
                    <Discovered
                      key={nodeId}
                      nodeId={nodeId}
                      selectedPath={folder?.path}
                      isAdded={isAdded}
                      onSelect={(found) => pick({ nodeId, path: found.path, isGit: found.is_git })}
                    />
                  </div>
                )}
              </section>
              {folder && (
                <Field label="프로젝트 이름">
                  {(id) => (
                    <>
                      <input
                        id={id}
                        value={name}
                        onChange={(e) => setName(e.target.value)}
                        placeholder={baseName(folder.path)}
                        spellCheck={false}
                        className={FIELD}
                      />
                      <PathPreview path={folder.path} />
                    </>
                  )}
                </Field>
              )}
            </>
          ) : (
            <>
              <section>
                <h3 className="mb-1.5 text-xs text-muted">상위 폴더</h3>
                <div className="flex items-center gap-3 rounded-lg border border-line bg-ink py-1.5 pr-1.5 pl-3">
                  <span
                    title={parent?.path}
                    className={`min-w-0 flex-1 truncate ${parent ? "font-mono text-xs" : "text-muted"}`}
                  >
                    {parent?.path ?? "새 프로젝트를 만들 곳을 고르세요"}
                  </span>
                  <button
                    type="button"
                    aria-expanded={choosingParent}
                    disabled={!nodeId}
                    onClick={() => setChoosingParent(!choosingParent)}
                    className={SMALL_BUTTON}
                  >
                    <span className="flex items-center gap-1.5">
                      <FolderIcon size={14} /> 상위 폴더 선택
                    </span>
                  </button>
                </div>
                {nodeId && choosingParent && (
                  <div className="mt-2">
                    <FolderBrowser
                      key={nodeId}
                      nodeId={nodeId}
                      initialPath={parent?.path}
                      selectedPath={parent?.path}
                      onSelect={(chosen) => {
                        setParentFolder({ nodeId, path: chosen });
                        setChoosingParent(false);
                        setError("");
                        newNameInput.current?.focus();
                      }}
                    />
                  </div>
                )}
              </section>
              <Field label="새 프로젝트 이름">
                {(id) => (
                  <>
                    <input
                      ref={newNameInput}
                      id={id}
                      value={newName}
                      onChange={(e) => setNewName(e.target.value)}
                      placeholder="my-project"
                      spellCheck={false}
                      autoCapitalize="off"
                      autoCorrect="off"
                      className={FIELD}
                    />
                    <PathPreview
                      path={parent ? joinPath(parent.path, folderName || "…") : ""}
                    />
                  </>
                )}
              </Field>
              <div className="flex items-center justify-between gap-3">
                <span>Git 저장소 초기화</span>
                <Switch label="Git 저장소 초기화" checked={initGit} onChange={setInitGit} />
              </div>
            </>
          )}
          {(error || problem) && (
            <p role="alert" className="selectable break-words text-danger">
              {error || problem}
            </p>
          )}
        </div>

        <footer className="flex items-center justify-end gap-3 border-t border-line px-5 py-3">
          <kbd className="font-sans text-xs text-muted">{SUBMIT_KEY}</kbd>
          <button
            type="submit"
            disabled={!ready}
            className="rounded-lg bg-shell-deep px-4 py-1.5 font-semibold disabled:opacity-40"
          >
            {mode === "existing" ? (saving ? "연결 중…" : "연결") : saving ? "만드는 중…" : "만들기"}
          </button>
        </footer>
      </form>
    </dialog>
  );
}

function PathPreview({ path }: { path: string }) {
  return (
    <p className="selectable mt-1.5 min-h-4 font-mono text-xs leading-4 break-all text-muted">{path}</p>
  );
}

interface DiscoveredProps {
  nodeId: string;
  selectedPath?: string;
  isAdded: (path: string) => boolean;
  onSelect: (project: DiscoveredProject) => void;
}

/** Projects found on a server, one click each. Give it a `key` per server. */
function Discovered({ nodeId, selectedPath, isAdded, onSelect }: DiscoveredProps) {
  const [found, setFound] = useState<DiscoveredProject[]>();
  const [error, setError] = useState("");
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let stale = false;
    setError("");
    api.discoverProjects(nodeId).then(
      (list) => !stale && setFound(list),
      (e: Error) => !stale && setError(e.message),
    );
    return () => {
      stale = true;
    };
  }, [nodeId, attempt]);

  if (error) {
    return (
      <div role="alert" className="flex items-center gap-3 rounded-lg border border-line bg-ink px-3 py-3">
        <p className="selectable min-w-0 flex-1 text-xs break-words text-danger">
          프로젝트를 찾지 못했습니다: {error}
        </p>
        <button type="button" onClick={() => setAttempt(attempt + 1)} className={SMALL_BUTTON}>
          다시 시도
        </button>
      </div>
    );
  }
  if (!found || found.length === 0) {
    return (
      <p role="status" className="rounded-lg border border-line bg-ink px-3 py-6 text-center text-muted">
        {found
          ? "찾은 프로젝트가 없습니다. 폴더 탐색기에서 직접 고르세요."
          : "프로젝트를 찾는 중…"}
      </p>
    );
  }
  return (
    <ul className="grid max-h-60 grid-cols-2 gap-2 overflow-y-auto p-0.5">
      {found.map((project) => {
        const added = isAdded(project.path);
        const selected = project.path === selectedPath;
        return (
          <li key={project.path} className="min-w-0">
            <button
              type="button"
              aria-pressed={selected}
              disabled={added}
              title={project.path}
              onClick={() => onSelect(project)}
              className="w-full rounded-lg border border-line bg-ink px-3 py-2 text-left not-disabled:hover:border-muted/50 disabled:opacity-45 aria-pressed:border-shell aria-pressed:bg-shell-deep/30"
            >
              <span className="flex items-center gap-2">
                <span className="min-w-0 truncate font-medium">{project.name}</span>
                {project.is_git && <GitBadge />}
                {added && <span className="ml-auto shrink-0 text-[11px] text-muted">추가됨</span>}
              </span>
              <span className="mt-0.5 block truncate font-mono text-[11px] text-muted">{project.path}</span>
            </button>
          </li>
        );
      })}
    </ul>
  );
}

export function NodeLabel({ node }: { node: Node }) {
  const offline = node.mode === "offline";
  const gui = hasGui(node);
  return (
    <>
      <span
        className={`size-2 shrink-0 rounded-full ${offline ? "bg-muted/50" : "bg-shell"}`}
        title={offline ? "오프라인" : "온라인"}
      />
      <span className={`truncate ${offline ? "text-muted" : ""}`}>{node.name}</span>
      {node.is_main_host && (
        <span className="shrink-0 rounded-sm bg-shell-deep/60 px-1.5 text-[10px] leading-4 font-semibold">
          기본
        </span>
      )}
      <span className="ml-auto flex shrink-0 items-center gap-1.5 text-xs text-muted">
        {offline && "오프라인 · "}
        {OS_NAMES[node.os]}
        <MachineIcon gui={gui} />
      </span>
    </>
  );
}

/** A monitor for machines with a screen, a rack unit for headless ones. */
function MachineIcon({ gui }: { gui: boolean }) {
  return (
    <svg
      width="14"
      height="14"
      viewBox="0 0 14 14"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.2"
      strokeLinecap="round"
      role="img"
      aria-label={gui ? "GUI 있음" : "GUI 없음"}
    >
      {gui ? (
        <path d="M2 2.5h10v7H2zM5 12h4M7 9.5V12" />
      ) : (
        <path d="M2 2.5h10v4H2zM2 7.5h10v4H2zM4 4.5h.01M4 9.5h.01" />
      )}
    </svg>
  );
}

export function Field({ label, children }: { label: string; children: (id: string) => ReactNode }) {
  const id = useId();
  return (
    <div>
      <label htmlFor={id} className="mb-1.5 block text-xs text-muted">
        {label}
      </label>
      {children(id)}
    </div>
  );
}

interface SelectProps {
  id: string;
  value: string;
  options: { value: string; text: string; label: ReactNode }[];
  empty: string;
  onChange: (value: string) => void;
}

/** A select whose options can hold dots and badges. Focus stays on the button. */
export function Select({ id, value, options, empty, onChange }: SelectProps) {
  const [open, setOpen] = useState(false);
  const [cursor, setCursor] = useState(0);
  const list = useRef<HTMLUListElement>(null);
  const listId = useId();
  const index = options.findIndex((o) => o.value === value);

  const show = () => {
    setCursor(Math.max(0, index));
    setOpen(true);
  };
  const choose = (i: number) => {
    const option = options[i];
    if (option) onChange(option.value);
    setOpen(false);
  };
  useEffect(() => {
    if (open) list.current?.children[cursor]?.scrollIntoView({ block: "nearest" });
  }, [open, cursor]);

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.metaKey || e.ctrlKey) return;
    if (!open) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        show();
      }
      return;
    }
    const last = options.length - 1;
    const moves: Record<string, number> = {
      ArrowDown: Math.min(last, cursor + 1),
      ArrowUp: Math.max(0, cursor - 1),
      Home: 0,
      End: last,
    };
    const move = moves[e.key];
    if (move !== undefined) setCursor(move);
    else if (e.key === "Enter" || e.key === " ") choose(cursor);
    else if (e.key === "Escape") setOpen(false);
    else return;
    // Also tells the dialog that this Escape is already used.
    e.preventDefault();
  };

  return (
    <div className="relative">
      <button
        id={id}
        type="button"
        role="combobox"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={listId}
        aria-activedescendant={open ? `${listId}-${cursor}` : undefined}
        disabled={options.length === 0}
        onClick={() => (open ? setOpen(false) : show())}
        onKeyDown={onKeyDown}
        onBlur={() => setOpen(false)}
        className={`${FIELD} flex items-center gap-2 text-left hover:border-muted/50 disabled:text-muted`}
      >
        {options[index]?.label ?? empty}
        <span aria-hidden className={`shrink-0 text-muted ${index < 0 ? "ml-auto" : ""}`}>
          ▾
        </span>
      </button>
      {open && (
        <ul
          ref={list}
          id={listId}
          role="listbox"
          className="absolute inset-x-0 top-full z-10 mt-1 max-h-48 overflow-y-auto rounded-lg border border-line bg-raised p-1 shadow-xl shadow-black/60"
          // Keeps focus on the button, whose blur closes the list.
          onPointerDown={(e) => e.preventDefault()}
          onMouseDown={(e) => e.preventDefault()}
        >
          {options.map((o, i) => (
            <li
              key={o.value}
              id={`${listId}-${i}`}
              role="option"
              aria-label={o.text}
              aria-selected={o.value === value}
              onPointerMove={() => setCursor(i)}
              onClick={() => choose(i)}
              className={`flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 ${i === cursor ? "bg-line" : ""}`}
            >
              {o.label}
              <span aria-hidden className="w-3 shrink-0 text-shell">
                {o.value === value && "✓"}
              </span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
