import { useEffect, useId, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { api } from "../api";
import type { Node, Project, Worktree } from "../types";
import { branchError, childWorktrees } from "../useWorktrees";
import { FIELD, Field, NodeLabel, Select, SUBMIT_KEY } from "./ProjectModal";

interface Props {
  /** The copies of one project, one per server. */
  copies: Project[];
  nodes: Node[];
  /** By project id. */
  worktrees: Readonly<Record<string, Worktree[]>>;
  /** The copy chosen at first. */
  initialProjectId: string;
  /** Where a new branch starts at first, such as the branch it was asked from. */
  initialBase?: string;
  /** With a `nodeId`, the repository is copied to that server first. */
  onCreate: (project: Project, branch: string, base?: string, nodeId?: string) => Promise<void>;
  onClose: () => void;
}

type Mode = "new" | "existing";

const MODES: { value: Mode; label: string }[] = [
  { value: "new", label: "새 브랜치 만들기" },
  { value: "existing", label: "기존 브랜치 열기" },
];

/** Names, on which server and from which branch, a new branch workspace. */
export function BranchModal(props: Props) {
  const { copies, nodes, worktrees, initialProjectId, initialBase, onCreate, onClose } = props;
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const [mode, setMode] = useState<Mode>("new");
  const [projectId, setProjectId] = useState(initialProjectId);
  /** A server without a copy, which gets one of `project`. */
  const [copyTo, setCopyTo] = useState<string>();
  const [base, setBase] = useState(initialBase);
  const [name, setName] = useState("");
  const [picked, setPicked] = useState<string>();
  /** Undefined while they are read. */
  const [branches, setBranches] = useState<string[]>();
  const [error, setError] = useState("");
  const [saving, setSaving] = useState(false);

  const project = copies.find((p) => p.id === projectId) ?? copies[0]!;
  const nodeOf = (p: Project) => nodes.find((n) => n.id === p.node_id);
  const missing = nodes.filter((n) => !copies.some((p) => p.node_id === n.id));
  // An existing branch can only be opened where it is.
  const target = mode === "new" ? missing.find((n) => n.id === copyTo) : undefined;
  const offline = [target, nodeOf(project)].find((n) => n?.mode === "offline");

  useEffect(() => {
    let current = true;
    setBranches(undefined);
    api.branches(project.id).then(
      (names) => current && setBranches(names),
      // Typing a name still works; it starts at the current commit then.
      () => current && setBranches([]),
    );
    return () => {
      current = false;
    };
  }, [project.id]);

  useEffect(() => {
    const el = dialog.current!;
    if (!el.open) el.showModal();
  }, []);

  /** Branches that are checked out already, which cannot be opened twice. */
  const taken = [
    project.default_branch ?? "",
    ...(target ? [] : childWorktrees(project, worktrees[project.id]).map((w) => w.branch)),
  ];
  const all = branches ?? [];
  const bases = [...new Set([project.default_branch ?? "", ...all].filter(Boolean))];
  // A branch of another server may be missing here.
  const startAt = base && bases.includes(base) ? base : (project.default_branch ?? bases[0]);
  const openable = all.filter((b) => !taken.includes(b));
  const wanted = name.trim().toLowerCase();
  const shown = openable.filter((b) => b.toLowerCase().includes(wanted));

  const branch = mode === "new" ? name.trim() : (picked ?? "");
  const problem = mode === "new" && name.trim() ? branchError(name.trim(), taken) : "";
  const exists = mode === "new" && all.includes(name.trim());
  const ready = Boolean(branch) && !problem && !offline && !saving;

  const submit = async () => {
    if (!ready) return;
    setSaving(true);
    setError("");
    try {
      // A branch that exists is opened as it is.
      await onCreate(project, branch, mode === "new" && !exists ? startAt : undefined, target?.id);
      onClose();
    } catch (e) {
      setError((e as Error).message);
      setSaving(false);
    }
  };

  const onKeyDown = (e: KeyboardEvent) => {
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

  return (
    <dialog
      ref={dialog}
      aria-labelledby={titleId}
      className="modal"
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
          <h2 id={titleId} className="min-w-0 truncate text-[15px] font-semibold">
            새 브랜치 작업공간 <span className="font-normal text-muted">· {project.name}</span>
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

        <div className="space-y-4 px-5 pt-3">
          <div
            role="radiogroup"
            aria-label="만드는 방법"
            className="flex gap-1 rounded-lg border border-line bg-ink p-1"
          >
            {MODES.map((m) => (
              <label
                key={m.value}
                className="flex-1 cursor-pointer rounded-md py-1 text-center text-muted hover:text-text has-checked:bg-line has-checked:font-semibold has-checked:text-text has-focus-visible:outline-2 has-focus-visible:outline-shell"
              >
                <input
                  type="radio"
                  name="branch-mode"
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
          <div className={`grid gap-3 ${mode === "new" ? "grid-cols-2" : "grid-cols-1"}`}>
            <Field label="서버">
              {(id) => (
                <Select
                  id={id}
                  value={target?.id ?? project.id}
                  onChange={(next) => {
                    const isNew = missing.some((n) => n.id === next);
                    setCopyTo(isNew ? next : undefined);
                    if (!isNew) setProjectId(next);
                    setPicked(undefined);
                    setError("");
                  }}
                  empty="서버가 없습니다"
                  options={[
                    ...copies.map((p) => {
                      const node = nodeOf(p);
                      return {
                        value: p.id,
                        text: node?.name ?? p.node_id,
                        label: node ? <NodeLabel node={node} /> : <span className="truncate">{p.node_id}</span>,
                      };
                    }),
                    ...(mode === "new" ? missing : []).map((n) => ({
                      value: n.id,
                      text: n.name,
                      label: <NodeLabel node={n} />,
                    })),
                  ]}
                />
              )}
            </Field>
            {mode === "new" && (
              <Field label="시작 브랜치">
                {(id) => (
                  <Select
                    id={id}
                    value={startAt ?? ""}
                    onChange={setBase}
                    empty={branches ? "현재 커밋" : "불러오는 중…"}
                    options={bases.map((b) => ({
                      value: b,
                      text: b,
                      label: (
                        <>
                          <span className="truncate">{b}</span>
                          {b === project.default_branch && (
                            <span className="ml-auto shrink-0 text-[11px] text-muted">기본</span>
                          )}
                        </>
                      ),
                    }))}
                  />
                )}
              </Field>
            )}
          </div>
        </div>

        <div className="max-h-[calc(100vh-320px)] space-y-3 overflow-y-auto px-5 py-4">
          {mode === "new" ? (
            <Field label="새 브랜치 이름">
              {(id) => (
                <>
                  <input
                    id={id}
                    autoFocus
                    value={name}
                    readOnly={saving}
                    onChange={(e) => {
                      setName(e.target.value);
                      setError("");
                    }}
                    maxLength={200}
                    spellCheck={false}
                    autoCapitalize="off"
                    autoCorrect="off"
                    placeholder="feat-ui"
                    className={FIELD}
                  />
                  <p className="mt-1.5 min-h-4 text-xs text-muted">
                    {exists
                      ? `이미 있는 '${name.trim()}' 브랜치를 그대로 엽니다.`
                      : startAt
                        ? `${startAt}에서 갈라집니다.`
                        : ""}
                  </p>
                  {target && (
                    <p className="mt-1 text-xs text-muted">
                      {`${target.name}에는 이 저장소가 없어 먼저 복사합니다. 커밋하지 않은 변경은 복사되지 않습니다.`}
                    </p>
                  )}
                </>
              )}
            </Field>
          ) : (
            <section>
              <input
                type="search"
                autoFocus
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="브랜치 검색"
                aria-label="브랜치 검색"
                spellCheck={false}
                className={`${FIELD} mb-2`}
              />
              {shown.length > 0 ? (
                <ul aria-label="열 수 있는 브랜치" className="grid max-h-60 grid-cols-2 gap-2 overflow-y-auto p-0.5">
                  {shown.map((b) => (
                    <li key={b} className="min-w-0">
                      <button
                        type="button"
                        aria-pressed={picked === b}
                        title={b}
                        onClick={() => setPicked(b)}
                        onDoubleClick={() => {
                          setPicked(b);
                          void submit();
                        }}
                        className="w-full truncate rounded-lg border border-line bg-ink px-3 py-2 text-left hover:border-muted/50 aria-pressed:border-shell aria-pressed:bg-shell-deep/30"
                      >
                        {b}
                      </button>
                    </li>
                  ))}
                </ul>
              ) : (
                <p role="status" className="rounded-lg border border-line bg-ink px-3 py-6 text-center text-muted">
                  {branches === undefined
                    ? "브랜치를 불러오는 중…"
                    : wanted
                      ? "일치하는 브랜치가 없습니다."
                      : "작업공간 없이 남아 있는 브랜치가 없습니다."}
                </p>
              )}
            </section>
          )}
          {(error || problem || offline) && (
            <p role="alert" className="selectable break-words text-danger">
              {error || problem || `${offline?.name} 서버는 오프라인입니다.`}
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
            {saving ? (target ? "저장소 복사 중…" : "만드는 중…") : mode === "new" && !exists ? "만들기" : "열기"}
          </button>
        </footer>
      </form>
    </dialog>
  );
}
