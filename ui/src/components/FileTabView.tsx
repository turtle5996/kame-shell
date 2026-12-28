import { lazy, memo, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { api } from "../api";
import { diffGutters, diffRuns, type DiffKind } from "../diff";
import { mediaPreview, type MediaPreviewKind } from "../fileKind";
import { FILE_MANAGER, joinProjectPath, revealInFinder } from "../finder";
import type { OpenTab } from "../openTabs";
import type { Project } from "../types";
import { workspaceKey } from "../useWorktrees";
import { ExternalFolderIcon } from "./Icons";

/** CodeMirror is only loaded once a file is opened. */
const CodeEditor = lazy(() => import("./CodeEditor"));

interface Props {
  project: Project;
  /** The main checkout when omitted. */
  worktreeId?: string | null;
  tab: OpenTab;
  /** Whether this tab is on screen. Others stay mounted to keep their place. */
  active: boolean;
  /** Read again whenever this grows. */
  revision: number;
  /** The folder of the workspace, if it can be shown in the Finder of this machine. */
  finderRoot: string | null;
}

/** One file, editable, or the uncommitted changes of a project, filling the center pane. */
export const FileTabView = memo(function FileTabView(props: Props) {
  const { project, worktreeId, tab, active, revision, finderRoot } = props;
  const { kind, path } = tab;
  const preview = kind === "file" ? mediaPreview(path) : null;
  /** A new object for every read, also when the text is the same. */
  const [loaded, setLoaded] = useState<{ text: string }>();
  const [media, setMedia] = useState<{ kind: MediaPreviewKind; url: string; bytes: number }>();
  const [error, setError] = useState("");
  const [finderError, setFinderError] = useState("");
  /** Counts reads, so only the last one is shown. */
  const reads = useRef(0);
  const mediaUrlRef = useRef<string | null>(null);

  const replaceMedia = useCallback((next: { kind: MediaPreviewKind; url: string; bytes: number } | undefined) => {
    if (mediaUrlRef.current) URL.revokeObjectURL(mediaUrlRef.current);
    mediaUrlRef.current = next?.url ?? null;
    setMedia(next);
  }, []);

  useEffect(() => {
    return () => {
      if (mediaUrlRef.current) {
        URL.revokeObjectURL(mediaUrlRef.current);
        mediaUrlRef.current = null;
      }
    };
  }, []);

  // Every time the tab comes into view: an AI may have changed the file meanwhile.
  useEffect(() => {
    if (!active) return;
    const read = ++reads.current;
    if (preview) {
      const controller = new AbortController();
      api.readFileBlob(project, path, preview.mime, worktreeId, controller.signal).then(
        (blob) => {
          if (read !== reads.current) return;
          replaceMedia({ kind: preview.kind, url: URL.createObjectURL(blob), bytes: blob.size });
          setLoaded(undefined);
          setError("");
        },
        (e: Error) => {
          if (read === reads.current && e.name !== "AbortError") setError(e.message);
        },
      );
      return () => controller.abort();
    }
    const load =
      kind === "file"
        ? api.readFile(project, path, worktreeId).then((f) => f.content)
        : api.diff(project, path, worktreeId).then((d) => d.diff + (d.truncated ? "\n… (너무 길어 생략됨)" : ""));
    load.then(
      (text) => {
        if (read !== reads.current) return;
        replaceMedia(undefined);
        setLoaded({ text });
        setError("");
      },
      (e: Error) => {
        if (read === reads.current) setError(e.message);
      },
    );
  }, [project, worktreeId, kind, path, preview?.kind, preview?.mime, active, revision, replaceMedia]);
  /** What is still being read may be older than what was just saved. */
  const onSaved = useCallback(() => void reads.current++, []);

  return (
    <section
      className={`min-h-0 flex-1 flex-col ${active ? "flex" : "hidden"}`}
      aria-label={kind === "diff" ? "변경 사항" : path}
    >
      {finderRoot && kind === "file" && (
        <header className="flex items-center gap-2 border-b border-line px-4 py-1 text-xs text-muted">
          <span className="selectable min-w-0 truncate" title={path}>
            {path}
          </span>
          <button
            type="button"
            title={`${FILE_MANAGER}에서 보기`}
            onClick={() => {
              setFinderError("");
              revealInFinder(joinProjectPath(finderRoot, path)).catch((e: Error) => setFinderError(e.message));
            }}
            className="flex shrink-0 items-center gap-1 rounded-md px-1.5 py-0.5 hover:bg-raised hover:text-text"
          >
            <ExternalFolderIcon size={13} /> {FILE_MANAGER}
          </button>
          {finderError && (
            <span role="alert" className="selectable min-w-0 flex-1 break-words text-danger">
              ✕ {finderError}
            </span>
          )}
        </header>
      )}
      {error && (
        <p role="alert" className="selectable px-5 py-3 break-words text-danger">
          {error}
        </p>
      )}
      {!loaded && !media && !error && <p className="px-5 py-3 text-muted">불러오는 중…</p>}
      {media && media.kind === "image" && kind === "file" && (
        <ImagePreview url={media.url} bytes={media.bytes} path={path} />
      )}
      {media && media.kind === "video" && kind === "file" && (
        <VideoPreview url={media.url} bytes={media.bytes} active={active} />
      )}
      {loaded && kind === "file" && (
        <Editor project={project} worktreeId={worktreeId} path={path} loaded={loaded} onSaved={onSaved} />
      )}
      {loaded && kind === "diff" && (
        <div className="selectable min-h-0 flex-1 overflow-auto py-3 font-mono text-[13px] leading-5">
          {loaded.text === "" ? (
            <p className="px-5 font-sans text-muted">커밋되지 않은 변경이 없습니다.</p>
          ) : (
            <Diff text={loaded.text} />
          )}
        </div>
      )}
    </section>
  );
});

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

function ImagePreview({ url, bytes, path }: { url: string; bytes: number; path: string }) {
  const [actualSize, setActualSize] = useState(false);
  const [size, setSize] = useState<{ w: number; h: number } | null>(null);

  useEffect(() => {
    setSize(null);
  }, [url]);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-0 flex-1 overflow-auto bg-[radial-gradient(circle,rgba(255,255,255,0.06)_1px,transparent_1px)] bg-[length:16px_16px] p-4">
        <img
          src={url}
          alt={path}
          onLoad={(e) => setSize({ w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })}
          onClick={() => setActualSize((prev) => !prev)}
          title={actualSize ? "클릭하여 화면에 맞추기" : "클릭하여 원본 크기로 보기"}
          className={
            actualSize
              ? "m-auto max-w-none cursor-zoom-out rounded border border-line/60 shadow-sm"
              : "m-auto max-h-full max-w-full cursor-zoom-in rounded border border-line/60 object-contain shadow-sm"
          }
        />
      </div>
      <div className="flex items-center gap-2 border-t border-line px-4 py-1.5 text-xs text-muted">
        <span className="min-w-0 flex-1 truncate">
          {size ? `${size.w} × ${size.h}` : "이미지"} · {formatBytes(bytes)}
        </span>
        <button
          type="button"
          onClick={() => setActualSize((prev) => !prev)}
          className="shrink-0 rounded-md border border-line px-2 py-0.5 text-text hover:bg-raised"
        >
          {actualSize ? "화면 맞춤" : "원본 크기"}
        </button>
      </div>
    </div>
  );
}

function formatDuration(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) return "";
  const total = Math.floor(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}

function VideoPreview({ url, bytes, active }: { url: string; bytes: number; active: boolean }) {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const [meta, setMeta] = useState<{ w: number; h: number; duration: number } | null>(null);
  const [unsupported, setUnsupported] = useState(false);

  useEffect(() => {
    setMeta(null);
    setUnsupported(false);
  }, [url]);

  useEffect(() => {
    if (!active && videoRef.current && !videoRef.current.paused) {
      videoRef.current.pause();
    }
  }, [active]);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-0 flex-1 items-center justify-center overflow-auto bg-black/40 p-4">
        {unsupported ? (
          <p role="alert" className="px-4 text-center text-sm text-muted">
            이 앱에서 재생할 수 없는 영상 형식 또는 코덱입니다.
          </p>
        ) : (
          <video
            ref={videoRef}
            src={url}
            controls
            playsInline
            preload="metadata"
            onLoadedMetadata={(e) => {
              const v = e.currentTarget;
              setMeta({ w: v.videoWidth, h: v.videoHeight, duration: v.duration });
            }}
            onError={() => setUnsupported(true)}
            className="max-h-full max-w-full rounded border border-line/60 bg-black shadow-sm"
          />
        )}
      </div>
      <div className="flex items-center gap-2 border-t border-line px-4 py-1.5 text-xs text-muted">
        <span className="min-w-0 flex-1 truncate">
          {meta && meta.w > 0 && meta.h > 0 ? `${meta.w} × ${meta.h}` : "영상"}
          {meta && formatDuration(meta.duration) ? ` · ${formatDuration(meta.duration)}` : ""}
          {` · ${formatBytes(bytes)}`}
        </span>
      </div>
    </div>
  );
}

const DIFF_STYLES: Record<DiffKind, string> = {
  meta: "text-muted",
  hunk: "bg-cyan-400/10 text-cyan-300/80",
  add: "bg-shell/15 text-shell",
  remove: "bg-danger/15 text-danger",
  context: "",
};

function Diff({ text }: { text: string }) {
  const runs = useMemo(() => diffRuns(text), [text]);
  const gutters = useMemo(() => diffGutters(runs), [runs]);
  return (
    // As wide as its longest line, so the tints reach the end when scrolled.
    <div className="w-max min-w-full">
      {runs.map((run, i) => (
        <div key={i} className={`flex ${DIFF_STYLES[run.kind]}`}>
          <pre
            aria-hidden
            className="sticky left-0 shrink-0 border-r border-line bg-ink pr-3 pl-4 text-muted/60 select-none"
          >
            {gutters[i]}
          </pre>
          <pre className="pr-6 pl-4">{run.lines.join("\n") || " "}</pre>
        </div>
      ))}
    </div>
  );
}

/** Unsaved edits, by workspace and path. They outlive the editor, so leaving a file loses nothing. */
const drafts = new Map<string, { base: string; text: string }>();
const draftListeners = new Set<() => void>();

function setDraft(key: string, draft: { base: string; text: string } | null) {
  if (draft) drafts.set(key, draft);
  else drafts.delete(key);
  draftListeners.forEach((listener) => listener());
}

function subscribeDrafts(listener: () => void) {
  draftListeners.add(listener);
  return () => void draftListeners.delete(listener);
}

const draftKey = (project: Project, worktreeId: string | null | undefined, path: string) =>
  `${workspaceKey(project.id, worktreeId)}:${path}`;

/** Whether the file of a tab has unsaved edits. */
export const useDirty = (project: Project | null, worktreeId: string | null | undefined, tab: OpenTab) =>
  useSyncExternalStore(
    subscribeDrafts,
    () => tab.kind === "file" && project !== null && drafts.has(draftKey(project, worktreeId, tab.path)),
  );

/** The editor only knows `\n`. */
const toLf = (content: string) => content.replace(/\r\n/g, "\n");

interface EditorProps {
  project: Project;
  worktreeId?: string | null;
  path: string;
  /** The file as it was last read. */
  loaded: { text: string };
  onSaved: () => void;
}

function Editor({ project, worktreeId, path, loaded, onSaved }: EditorProps) {
  const key = draftKey(project, worktreeId, path);
  const content = loaded.text;
  /** The file as it was when the edit began. */
  const [base, setBase] = useState(() => drafts.get(key)?.base ?? content);
  const [text, setText] = useState(() => drafts.get(key)?.text ?? toLf(content));
  const [working, setWorking] = useState(false);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState("");
  const dirty = text !== toLf(base);

  // Read again: shown at once, unless there are edits. Those are only overwritten on request.
  useLayoutEffect(() => {
    if (drafts.has(key)) return;
    setBase(loaded.text);
    setText(toLf(loaded.text));
    setError("");
  }, [key, loaded]);

  const change = (next: string) => {
    setText(next);
    setSaved(false);
    setDraft(key, next === toLf(base) ? null : { base, text: next });
  };
  /** Takes over what is on disk and keeps the edits, including those made meanwhile. */
  const rebase = (disk: string) => {
    const latest = drafts.get(key)?.text;
    setBase(disk);
    setDraft(key, latest === undefined || latest === toLf(disk) ? null : { base: disk, text: latest });
  };
  const run = async (job: () => Promise<void>) => {
    if (working || !dirty) return;
    setWorking(true);
    setSaved(false);
    setError("");
    try {
      await job();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setWorking(false);
    }
  };
  const save = () =>
    run(async () => {
      // An AI may have changed the file since it was opened.
      const disk = (await api.readFile(project, path, worktreeId)).content;
      if (disk !== base) {
        rebase(disk);
        throw new Error("그사이 파일이 변경되었습니다. 다시 저장하면 덮어씁니다.");
      }
      const next = base.includes("\r\n") ? text.replace(/\n/g, "\r\n") : text;
      await api.writeFile(project, path, next, worktreeId);
      onSaved();
      rebase(next);
      setSaved(true);
    });
  const revert = () =>
    run(async () => {
      const disk = (await api.readFile(project, path, worktreeId)).content;
      setDraft(key, null);
      setBase(disk);
      setText(toLf(disk));
    });

  return (
    <div
      className="flex min-h-0 flex-1 flex-col"
      onKeyDown={(e) => {
        // With a Korean layout the S key may report the letter it types.
        const isS = e.key.toLowerCase() === "s" || e.key === "ㄴ";
        if (isS && (e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey) {
          e.preventDefault();
          void save();
        } else if (e.key === "Escape" && !e.defaultPrevented && !e.nativeEvent.isComposing) {
          // This Escape only leaves the editor, not the workspace.
          e.preventDefault();
          (e.target as HTMLElement).blur();
        }
      }}
    >
      <Suspense fallback={<p className="min-h-0 flex-1 px-5 py-3 text-muted">불러오는 중…</p>}>
        <CodeEditor key={key} path={path} value={text} readOnly={working} onChange={change} ariaLabel={`${path} 편집`} />
      </Suspense>
      <div className="flex items-center gap-2 border-t border-line px-4 py-1.5 text-xs">
        <p
          role="status"
          className={`selectable min-w-0 flex-1 break-words ${error ? "text-danger" : saved && !dirty ? "text-shell" : "text-muted"}`}
        >
          {error ? `✕ ${error}` : dirty ? "수정됨" : saved && "✓ 저장했습니다."}
        </p>
        {dirty && (
          <button
            type="button"
            disabled={working}
            onClick={() => void revert()}
            className="shrink-0 rounded-md px-2 py-0.5 text-muted hover:bg-raised hover:text-text disabled:opacity-40"
          >
            되돌리기
          </button>
        )}
        <button
          type="button"
          title="⌘S / Ctrl+S"
          disabled={!dirty || working}
          onClick={() => void save()}
          className="shrink-0 rounded-md border border-line px-2 py-0.5 hover:bg-raised disabled:opacity-40"
        >
          {working ? "처리 중…" : "저장"}
        </button>
      </div>
    </div>
  );
}
