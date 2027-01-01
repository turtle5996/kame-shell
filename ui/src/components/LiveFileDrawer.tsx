import { useCallback, useEffect, useId, useRef, useState, type ClipboardEvent, type DragEvent, type KeyboardEvent, type ReactNode } from "react";
import { api, readBase64 } from "../api";
import { downloadFile } from "../finder";
import {
  isImageFile,
  isMarkdownFile,
  isTextFile,
  MAX_LIVE_FILE_BYTES,
  mimeOf,
  toLiveImage,
} from "../liveFiles";
import type { LiveFileItem, Node, Project } from "../types";
import type { LiveVoice } from "../useLiveVoice";
import { RefreshIcon } from "./Icons";
import { Markdown } from "./Markdown";
import { BUTTON, formatSize, formatTime, PRIMARY } from "./SettingsParts";

type Live = Pick<LiveVoice, "status" | "unreadFiles" | "latestFile" | "clearUnreadFiles" | "sendLiveFile">;

interface Props {
  open: boolean;
  onClose: () => void;
  live: Live;
  projects: Project[];
  nodes: Node[];
}

type Filter = "all" | "note" | "file";
const FILTERS: { value: Filter; label: string }[] = [
  { value: "all", label: "전체" },
  { value: "note", label: "음성 메모" },
  { value: "file", label: "파일" },
];
const SOURCES: Record<string, string> = { dictation: "받아쓰기", ai: "AI", user: "내 파일" };
const FIELD = "min-w-0 rounded-md border border-line bg-ink px-2.5 py-1 placeholder:text-muted";

const messageOf = (e: unknown) => (e instanceof Error ? e.message : String(e));
const matches = (item: LiveFileItem, filter: Filter) => filter === "all" || (item.kind === "note") === (filter === "note");

/** The voice notes and files of live calls, during a call and without one. */
export function LiveFileDrawer({ open, ...props }: Props) {
  return open ? <Drawer {...props} /> : null;
}

function Drawer({ onClose, live, projects, nodes }: Omit<Props, "open">) {
  const dialog = useRef<HTMLDialogElement>(null);
  const picker = useRef<HTMLInputElement>(null);
  const titleId = useId();
  const [items, setItems] = useState<LiveFileItem[] | null>(null);
  const [filter, setFilter] = useState<Filter>("all");
  // Whoever comes for a new file sees it at once.
  const [selectedId, setSelectedId] = useState(() => (live.unreadFiles > 0 ? (live.latestFile?.id ?? null) : null));
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [uploading, setUploading] = useState(0);
  const [dragging, setDragging] = useState(false);
  const entered = useRef<EventTarget | null>(null);
  /** The open text has changes that are not saved. */
  const dirty = useRef(false);
  /** What waits for the user to give up those changes. */
  const [leaving, setLeaving] = useState<{ go: () => void } | null>(null);
  const liveRef = useRef(live);
  liveRef.current = live;
  const inCall = live.status === "live";

  // A native modal dialog traps focus and makes the rest of the window inert.
  useEffect(() => {
    const el = dialog.current!;
    if (!el.open) el.showModal();
  }, []);

  /** Only the newest answer counts. */
  const asked = useRef(0);
  const load = useCallback(async () => {
    const mine = ++asked.current;
    try {
      const list = await api.liveFiles();
      if (mine !== asked.current) return;
      setItems(list);
      setError("");
    } catch (e) {
      if (mine === asked.current) setError(messageOf(e));
    }
  }, []);
  const { latestFile, clearUnreadFiles } = live;
  useEffect(() => {
    void load();
    clearUnreadFiles();
  }, [load, latestFile, clearUnreadFiles]);

  const leave = (go: () => void) => {
    if (dirty.current) setLeaving({ go });
    else go();
  };
  const close = () => leave(onClose);
  const select = (id: string) => {
    if (id !== selectedId) leave(() => setSelectedId(id));
  };
  const setDirty = useCallback((next: boolean) => {
    dirty.current = next;
    if (!next) setLeaving(null);
  }, []);
  const change = useCallback(
    (item: LiveFileItem) => setItems((list) => list?.map((i) => (i.id === item.id ? item : i)) ?? null),
    [],
  );
  const remove = useCallback((id: string) => {
    // A list that is on its way may still have it.
    asked.current++;
    setItems((list) => list?.filter((i) => i.id !== id) ?? null);
    setSelectedId((current) => (current === id ? null : current));
  }, []);

  /** Tells the call about a file that was just uploaded. */
  const share = async (file: File, item: LiveFileItem): Promise<boolean> => {
    if (liveRef.current.status !== "live") return false;
    const image = isImageFile(item) ? await toLiveImage(file, item.mime_type) : null;
    const text = !image && isTextFile(item) ? await file.text() : null;
    return liveRef.current.sendLiveFile(item, image ?? { text });
  };

  const upload = async (picked: Iterable<File>) => {
    // Copied now: a file input empties its list as soon as it is reset.
    const files = [...picked];
    if (files.length === 0) return;
    setError("");
    setNotice("");
    setUploading((n) => n + files.length);
    const problems: string[] = [];
    let done = 0;
    let shared = 0;
    let last = "";
    for (const file of files) {
      try {
        if (file.size > MAX_LIVE_FILE_BYTES) {
          throw new Error(`'${file.name}' 파일이 너무 큽니다. 100MB 이하의 파일만 올릴 수 있습니다.`);
        }
        const item = await api.uploadLiveFile({
          name: file.name,
          mime_type: mimeOf(file),
          data_base64: await readBase64(file, file.name),
        });
        done++;
        last = item.id;
        if (await share(file, item)) shared++;
      } catch (e) {
        problems.push(messageOf(e));
      } finally {
        setUploading((n) => n - 1);
      }
    }
    if (done > 0) {
      await load();
      setNotice(`파일 ${done}개를 올렸습니다.${shared > 0 ? ` ${shared}개를 통화에도 공유했습니다.` : ""}`);
      if (!dirty.current) setSelectedId(last);
    }
    // After `load`, which clears it.
    if (problems.length > 0) setError(problems.join("\n"));
  };

  const hasFiles = (e: DragEvent) => e.dataTransfer.types.includes("Files");
  const dropZone = {
    onDragEnter: (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      entered.current = e.target;
      setDragging(true);
    },
    onDragOver: (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = "copy";
    },
    onDragLeave: (e: DragEvent) => {
      // Moving between children enters the next one before leaving the last.
      if (e.target === entered.current) setDragging(false);
    },
    onDrop: (e: DragEvent) => {
      if (!hasFiles(e)) return;
      e.preventDefault();
      setDragging(false);
      void upload(e.dataTransfer.files);
    },
  };

  const onKeyDown = (e: KeyboardEvent) => {
    // Nothing typed here may reach the window's own shortcuts.
    e.stopPropagation();
    if (e.key !== "Escape" || e.defaultPrevented) return;
    e.preventDefault();
    if (!e.nativeEvent.isComposing && e.keyCode !== 229) close();
  };

  const onPaste = (e: ClipboardEvent) => {
    const files = [...(e.clipboardData?.files ?? [])];
    if (files.length === 0) return;
    e.preventDefault();
    void upload(files);
  };

  const shown = items?.filter((i) => matches(i, filter));
  const selected = items?.find((i) => i.id === selectedId);

  return (
    <dialog
      ref={dialog}
      tabIndex={-1}
      aria-labelledby={titleId}
      onKeyDown={onKeyDown}
      onPaste={onPaste}
      onCancel={(e) => {
        // The file picker has a cancel event of its own, which bubbles.
        if (e.target !== e.currentTarget) return;
        e.preventDefault();
        close();
      }}
      onPointerDown={(e) => {
        if (e.target === e.currentTarget) close();
      }}
      {...dropZone}
      className="slide-in m-0 ml-auto h-dvh max-h-none w-[min(960px,calc(100vw-48px))] max-w-none border-l border-line bg-panel text-text outline-none backdrop:bg-black/60"
    >
      <div className="relative flex h-full flex-col">
        <header className="flex shrink-0 flex-wrap items-center gap-2 border-b border-line px-4 py-3 text-xs">
          <h2 id={titleId} className="mr-2 text-[15px] font-semibold">
            라이브 보관함
          </h2>
          <div role="group" aria-label="보관함 필터" className="flex gap-1 rounded-lg border border-line bg-ink p-0.5">
            {FILTERS.map(({ value, label }) => (
              <Toggle key={value} on={filter === value} onClick={() => setFilter(value)}>
                {label}
              </Toggle>
            ))}
          </div>
          <div className="ml-auto flex items-center gap-2">
            <input
              ref={picker}
              type="file"
              multiple
              hidden
              aria-label="올릴 파일"
              onChange={(e) => {
                void upload(e.target.files ?? []);
                e.target.value = "";
              }}
            />
            <button type="button" onClick={() => picker.current?.click()} className={PRIMARY}>
              {uploading > 0 ? `올리는 중… (${uploading})` : "파일 올리기"}
            </button>
            <button type="button" aria-label="새로고침" title="새로고침" onClick={() => void load()} className={ICON_BUTTON}>
              <RefreshIcon size={14} />
            </button>
            <button type="button" aria-label="닫기" title="닫기 (Esc)" onClick={close} className={`${ICON_BUTTON} text-base`}>
              ×
            </button>
          </div>
        </header>

        {inCall && (
          <p className="flex shrink-0 items-center gap-2 border-b border-line bg-shell/10 px-4 py-1.5 text-xs text-shell">
            <span aria-hidden className="size-1.5 animate-pulse rounded-full bg-shell" />
            통화 중 · 올린 파일은 진행 중인 통화에도 공유됩니다
          </p>
        )}
        {leaving && (
          <div role="alert" className="flex shrink-0 items-center gap-2 border-b border-line bg-raised px-4 py-2 text-xs">
            <span className="mr-auto">저장하지 않은 변경 내용이 있습니다.</span>
            <button type="button" onClick={() => setLeaving(null)} className={BUTTON}>
              계속 편집
            </button>
            <button
              type="button"
              onClick={() => {
                setDirty(false);
                leaving.go();
              }}
              className={`${BUTTON} text-danger`}
            >
              변경 내용 버리기
            </button>
          </div>
        )}
        {error && (
          <p role="alert" className="selectable shrink-0 border-b border-line px-4 py-2 text-xs whitespace-pre-line text-danger">
            {error}
          </p>
        )}
        {notice && (
          <p role="status" className="shrink-0 border-b border-line px-4 py-2 text-xs text-shell">
            {notice}
          </p>
        )}

        <div className="flex min-h-0 flex-1">
          <div className="w-72 shrink-0 overflow-y-auto border-r border-line p-2">
            {!shown ? (
              <p className="p-3 text-xs text-muted">{error ? "목록을 불러오지 못했습니다." : "불러오는 중…"}</p>
            ) : shown.length === 0 ? (
              <p className="p-3 text-xs text-muted">
                {filter === "note" ? "아직 음성 메모가 없습니다." : "아직 파일이 없습니다. 여기로 끌어다 놓거나 붙여넣어 올릴 수 있습니다."}
              </p>
            ) : (
              <ul aria-label="보관함 목록" className="flex flex-col gap-1">
                {shown.map((item) => (
                  <li key={item.id}>
                    <Row item={item} selected={item.id === selectedId} onSelect={() => select(item.id)} />
                  </li>
                ))}
              </ul>
            )}
          </div>
          {selected ? (
            <Detail
              key={selected.id}
              item={selected}
              live={live}
              projects={projects}
              nodes={nodes}
              onDirty={setDirty}
              onChange={change}
              onRemoved={remove}
            />
          ) : (
            <p className="m-auto p-6 text-xs text-muted">왼쪽 목록에서 메모나 파일을 선택하세요.</p>
          )}
        </div>

        {dragging && (
          <div className="pointer-events-none absolute inset-2 z-10 grid place-items-center rounded-2xl border-2 border-dashed border-shell bg-ink/85 text-shell">
            <p className="text-center">
              여기에 놓아 파일 올리기
              <span className="mt-1 block text-xs text-muted">파일당 최대 100MB</span>
            </p>
          </div>
        )}
      </div>
    </dialog>
  );
}

const ICON_BUTTON = "grid size-7 place-items-center rounded-md text-muted hover:bg-line hover:text-text";

function Toggle({ on, onClick, children }: { on: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      aria-pressed={on}
      onClick={onClick}
      className={`rounded-md px-2.5 py-0.5 ${on ? "bg-line font-semibold text-text" : "text-muted hover:text-text"}`}
    >
      {children}
    </button>
  );
}

const Pill = ({ children }: { children: ReactNode }) => (
  <span className="max-w-32 truncate rounded-full border border-line px-1.5 text-[10px] leading-4 text-muted">{children}</span>
);

function Row({ item, selected, onSelect }: { item: LiveFileItem; selected: boolean; onSelect: () => void }) {
  return (
    <button
      type="button"
      aria-current={selected || undefined}
      onClick={onSelect}
      className={`flex w-full items-start gap-2.5 rounded-lg border px-2.5 py-2 text-left ${
        selected ? "border-shell/50 bg-raised" : "border-transparent hover:bg-raised"
      }`}
    >
      <FileMark item={item} />
      <span className="min-w-0 flex-1">
        <span title={item.name} className="block truncate">
          {item.title || item.name}
        </span>
        <span className="mt-0.5 flex flex-wrap gap-1">
          <Pill>{SOURCES[item.source] ?? item.source}</Pill>
          {(item.project || item.node) && <Pill>{item.project || item.node}</Pill>}
        </span>
        <span className="mt-0.5 block text-[11px] text-muted tabular-nums">
          {formatTime(item.updated_at)} · {formatSize(item.size_bytes)}
        </span>
      </span>
    </button>
  );
}

/** What kind of file it is, in two or three letters. */
function FileMark({ item }: { item: LiveFileItem }) {
  const [text, color] = isMarkdownFile(item)
    ? ["MD", "text-shell"]
    : isImageFile(item)
      ? ["IMG", "text-amber-300"]
      : ["FILE", "text-muted"];
  return (
    <span
      aria-hidden
      className={`grid size-8 shrink-0 place-items-center rounded-md border border-line bg-ink text-[9px] font-semibold ${color}`}
    >
      {text}
    </span>
  );
}

interface DetailProps {
  item: LiveFileItem;
  live: Live;
  projects: Project[];
  nodes: Node[];
  onDirty: (dirty: boolean) => void;
  onChange: (item: LiveFileItem) => void;
  onRemoved: (id: string) => void;
}

/** Mounted anew for each file. */
function Detail({ item, live, projects, nodes, onDirty, onChange, onRemoved }: DetailProps) {
  const image = isImageFile(item);
  /** Undefined until loaded, null for what is not text. */
  const [text, setText] = useState<string | null | undefined>(image ? null : undefined);
  const [draft, setDraft] = useState("");
  const [editing, setEditing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<{ text: string; failed?: boolean } | null>(null);
  const [copied, setCopied] = useState(false);
  const [dispatching, setDispatching] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const dirty = typeof text === "string" && draft !== text;
  const dirtyRef = useRef(dirty);
  dirtyRef.current = dirty;

  useEffect(() => onDirty(dirty), [dirty, onDirty]);
  useEffect(() => () => onDirty(false), [onDirty]);

  // Again when it changed on the server, but never over what is being written.
  useEffect(() => {
    if (image || dirtyRef.current) return;
    let current = true;
    api.liveFile(item.id).then(
      (detail) => {
        if (!current || dirtyRef.current) return;
        setText(detail.text ?? null);
        setDraft(detail.text ?? "");
      },
      (e) => current && setStatus({ text: messageOf(e), failed: true }),
    );
    return () => {
      current = false;
    };
  }, [item.id, item.updated_at, image]);

  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 1600);
    return () => clearTimeout(timer);
  }, [copied]);

  /** Runs one action at a time and says how it went. */
  const run = async (action: () => Promise<string>) => {
    setBusy(true);
    setStatus(null);
    try {
      const done = await action();
      if (done) setStatus({ text: done });
    } catch (e) {
      setStatus({ text: messageOf(e), failed: true });
    } finally {
      setBusy(false);
    }
  };

  const save = () =>
    run(async () => {
      const detail = await api.updateLiveFile(item.id, draft);
      const saved = detail.text ?? draft;
      setText(saved);
      setDraft(saved);
      onChange(detail.item);
      return "저장했습니다.";
    });
  const download = () =>
    run(async () => {
      const path = await downloadFile(api.liveFileDownloadUrl(item.id, true), item.name);
      return path ? `저장됨: ${path}` : "";
    });
  const copy = () =>
    run(async () => {
      try {
        await navigator.clipboard.writeText(draft);
      } catch {
        throw new Error("복사하지 못했습니다.");
      }
      setCopied(true);
      return "";
    });
  const sendToCall = () =>
    run(async () => {
      let picture = null;
      if (image) {
        const response = await fetch(api.liveFileDownloadUrl(item.id));
        if (!response.ok) throw new Error(`이미지를 불러오지 못했습니다. (HTTP ${response.status})`);
        picture = await toLiveImage(await response.blob(), item.mime_type);
      }
      if (!live.sendLiveFile(item, picture ?? { text })) throw new Error("통화로 보내지 못했습니다.");
      return image && !picture ? "이미지를 직접 보낼 수 없어 파일 정보만 통화로 보냈습니다." : "통화로 보냈습니다.";
    });
  const remove = () =>
    run(async () => {
      await api.deleteLiveFile(item.id);
      onRemoved(item.id);
      return "";
    });

  const unsaved = dirty ? "먼저 변경 내용을 저장하세요" : undefined;
  return (
    <section aria-label={item.title || item.name} className="flex min-w-0 flex-1 flex-col">
      <div className="flex shrink-0 items-center gap-3 px-4 pt-3 pb-2">
        <div className="min-w-0 flex-1">
          <h3 className="truncate font-semibold">{item.title || item.name}</h3>
          <p title={item.name} className="truncate text-[11px] text-muted">
            {item.name} · {formatSize(item.size_bytes)}
          </p>
        </div>
        {typeof text === "string" && (
          <div className="flex shrink-0 items-center gap-2 text-xs">
            <div role="group" aria-label="보기 방식" className="flex gap-1 rounded-lg border border-line bg-ink p-0.5">
              <Toggle on={!editing} onClick={() => setEditing(false)}>
                미리보기
              </Toggle>
              <Toggle on={editing} onClick={() => setEditing(true)}>
                편집
              </Toggle>
            </div>
            {(editing || dirty) && (
              <button type="button" disabled={!dirty || busy} onClick={() => void save()} className={PRIMARY}>
                저장
              </button>
            )}
          </div>
        )}
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-4 pb-3">
        {image ? (
          <ImagePreview key={item.updated_at} item={item} />
        ) : text === undefined ? (
          !status?.failed && <p className="text-xs text-muted">불러오는 중…</p>
        ) : text === null ? (
          <FileSummary item={item} />
        ) : editing ? (
          <textarea
            aria-label="내용 편집"
            value={draft}
            disabled={busy}
            spellCheck={false}
            onChange={(e) => setDraft(e.target.value)}
            className="selectable block h-full min-h-60 w-full resize-none rounded-lg border border-line bg-ink p-3 font-mono text-xs leading-relaxed"
          />
        ) : draft.trim() === "" ? (
          <p className="text-xs text-muted">내용이 없습니다.</p>
        ) : isMarkdownFile(item) ? (
          <div className="selectable">
            <Markdown content={draft} />
          </div>
        ) : (
          <pre className="selectable font-mono text-xs leading-relaxed break-words whitespace-pre-wrap">{draft}</pre>
        )}
      </div>

      {status && (
        <p
          role={status.failed ? "alert" : "status"}
          className={`selectable shrink-0 px-4 py-1.5 text-xs break-words ${status.failed ? "text-danger" : "text-shell"}`}
        >
          {status.text}
        </p>
      )}
      {dispatching && (
        <DispatchForm item={item} projects={projects} nodes={nodes} blocked={unsaved} busy={busy} run={run} />
      )}
      <div className="flex shrink-0 flex-wrap items-center gap-2 border-t border-line px-4 py-2.5 text-xs">
        <button type="button" disabled={busy} onClick={() => void download()} className={BUTTON}>
          다운로드
        </button>
        {typeof text === "string" && (
          <button type="button" disabled={busy} onClick={() => void copy()} className={BUTTON}>
            <span aria-live="polite">{copied ? "복사됨" : "복사"}</span>
          </button>
        )}
        <button
          type="button"
          aria-expanded={dispatching}
          onClick={() => setDispatching(!dispatching)}
          className={`${BUTTON} aria-expanded:bg-line`}
        >
          프로젝트로 보내기
        </button>
        {live.status === "live" && (
          <button
            type="button"
            disabled={busy || dirty || text === undefined}
            title={unsaved}
            onClick={() => void sendToCall()}
            className={`${BUTTON} text-shell`}
          >
            통화로 보내기
          </button>
        )}
        <span className="ml-auto flex gap-2">
          {deleting && (
            <button type="button" onClick={() => setDeleting(false)} className={BUTTON}>
              취소
            </button>
          )}
          <button
            type="button"
            disabled={busy}
            onClick={() => (deleting ? void remove() : setDeleting(true))}
            className={`${BUTTON} text-danger`}
          >
            {deleting ? "정말 삭제" : "삭제"}
          </button>
        </span>
      </div>
    </section>
  );
}

function ImagePreview({ item }: { item: LiveFileItem }) {
  const [broken, setBroken] = useState(false);
  if (broken) return <FileSummary item={item} />;
  return (
    <img
      src={api.liveFileDownloadUrl(item.id) || undefined}
      alt={item.title || item.name}
      onError={() => setBroken(true)}
      className="mx-auto max-h-full max-w-full rounded-lg border border-line object-contain"
    />
  );
}

/** For what cannot be shown here. */
function FileSummary({ item }: { item: LiveFileItem }) {
  const facts = [
    ["형식", item.mime_type],
    ["크기", formatSize(item.size_bytes)],
    ["추가", formatTime(item.created_at)],
    ["출처", SOURCES[item.source] ?? item.source],
  ];
  return (
    <div className="rounded-xl border border-line bg-raised p-4">
      <div className="flex items-center gap-3">
        <FileMark item={item} />
        <p className="selectable min-w-0 font-semibold break-all">{item.name}</p>
      </div>
      <dl className="mt-3 grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-xs">
        {facts.map(([name, value]) => (
          <div key={name} className="contents">
            <dt className="text-muted">{name}</dt>
            <dd className="selectable min-w-0 break-all">{value}</dd>
          </div>
        ))}
      </dl>
      <p className="mt-3 text-xs text-muted">미리 볼 수 없는 파일입니다. 다운로드해서 여세요.</p>
    </div>
  );
}

interface DispatchFormProps {
  item: LiveFileItem;
  projects: Project[];
  nodes: Node[];
  /** Why it cannot be sent right now. */
  blocked?: string;
  busy: boolean;
  run: (action: () => Promise<string>) => Promise<void>;
}

/** Hands the file to the AI of a project, or of a server without one. */
function DispatchForm({ item, projects, nodes, blocked, busy, run }: DispatchFormProps) {
  const [target, setTarget] = useState(() => {
    const project = projects.find((p) => p.id === item.project || p.name === item.project) ?? projects[0];
    return project ? `project:${project.id}` : nodes[0] ? `node:${nodes[0].id}` : "";
  });
  const [mode, setMode] = useState<"chat" | "worker">("chat");
  const [instruction, setInstruction] = useState("");
  const nodeName = (id: string) => nodes.find((n) => n.id === id)?.name ?? id;

  const send = () =>
    run(async () => {
      const id = target.slice(target.indexOf(":") + 1);
      const project = target.startsWith("project:") ? projects.find((p) => p.id === id) : undefined;
      if (!project && !nodes.some((n) => n.id === id)) throw new Error("보낼 곳을 선택하세요.");
      const { message } = await api.dispatchLiveFile(item.id, {
        ...(project ? { project_id: project.id, node_id: project.node_id } : { node_id: id }),
        mode,
        ...(instruction.trim() && { instruction: instruction.trim() }),
      });
      setInstruction("");
      return message || "보냈습니다.";
    });

  return (
    <form
      aria-label="프로젝트로 보내기"
      onSubmit={(e) => {
        e.preventDefault();
        if (!busy && !blocked && target) void send();
      }}
      className="flex shrink-0 flex-wrap items-center gap-2 border-t border-line bg-raised px-4 py-2.5 text-xs"
    >
      <select aria-label="보낼 프로젝트" value={target} onChange={(e) => setTarget(e.target.value)} className={`${FIELD} max-w-56`}>
        {!target && <option value="">보낼 곳 없음</option>}
        <optgroup label="프로젝트">
          {projects.map((p) => (
            <option key={p.id} value={`project:${p.id}`}>
              {p.name} · {nodeName(p.node_id)}
            </option>
          ))}
        </optgroup>
        <optgroup label="서버 (프로젝트 없이)">
          {nodes.map((n) => (
            <option key={n.id} value={`node:${n.id}`}>
              {n.name}
            </option>
          ))}
        </optgroup>
      </select>
      <div role="group" aria-label="보내는 방식" className="flex gap-1 rounded-lg border border-line bg-ink p-0.5">
        <Toggle on={mode === "chat"} onClick={() => setMode("chat")}>
          채팅
        </Toggle>
        <Toggle on={mode === "worker"} onClick={() => setMode("worker")}>
          워커
        </Toggle>
      </div>
      <input
        aria-label="지시 사항"
        placeholder="지시 사항 (선택)"
        value={instruction}
        onChange={(e) => setInstruction(e.target.value)}
        className={`${FIELD} flex-1 basis-40`}
      />
      <button type="submit" disabled={busy || !target || blocked !== undefined} title={blocked} className={PRIMARY}>
        {busy ? "처리 중…" : "전송"}
      </button>
    </form>
  );
}
