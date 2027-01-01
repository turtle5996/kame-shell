import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { api } from "../api";
import { clampWidth, DEFAULT_WIDTH, loadWidth, maxWidth, MIN_WIDTH, saveWidth } from "../panelWidth";
import type { TabTarget } from "../openTabs";
import type { Node, Project } from "../types";
import type { Transfers } from "../useTransfers";
import { useLiveVoiceContext } from "../useLiveVoice";
import { LiveMusicControls } from "./LiveMusicControls";
import { FilePanel } from "./FilePanel";
import { FolderIcon } from "./Icons";

const OPEN_KEY = "kame.rightPanelOpen";
const loadOpen = () => {
  try {
    return localStorage.getItem(OPEN_KEY) !== "0";
  } catch {
    return true;
  }
};

interface Props {
  project: Project;
  /** The branch workspace whose files are shown; the main checkout when omitted. */
  worktreeId?: string | null;
  /** The folder of the files, if it can be shown in the Finder of this machine. */
  finderRoot: string | null;
  nodes: Node[];
  transfers: Transfers;
  /** Path of the file on screen in the center. */
  selectedPath?: string;
  onOpenFile: (target: TabTarget) => void;
  onRefreshFiles: () => void;
  /** Shows a page in the AI's browser. */
  onOpenBrowserUrl: (url: string) => void;
}

/** Next to an open workspace: the project's files. */
export function RightPanel(props: Props) {
  const live = useLiveVoiceContext();
  const { music } = live;
  const { project, worktreeId, finderRoot, nodes, transfers, selectedPath, onOpenFile, onRefreshFiles, onOpenBrowserUrl } = props;

  /** The server this window talks to. It can only show pages from its own disk. */
  const [ownNodeId, setOwnNodeId] = useState<string>();
  useEffect(() => {
    let stale = false;
    // Without an answer, pages are just not offered to the browser.
    api.ownNode().then((node) => stale || setOwnNodeId(node.id), () => undefined);
    return () => {
      stale = true;
    };
  }, []);

  const [open, setOpen] = useState(loadOpen);
  const toggle = (next: boolean) => {
    setOpen(next);
    try {
      localStorage.setItem(OPEN_KEY, next ? "1" : "0");
    } catch {
      // Without storage it lasts until the app restarts.
    }
  };

  /** The width the user chose. A small window only limits what is shown. */
  const [preferred, setPreferred] = useState(loadWidth);
  const [windowWidth, setWindowWidth] = useState(window.innerWidth);
  const width = clampWidth(preferred, windowWidth);
  const [dragging, setDragging] = useState(false);
  const drag = useRef<{ x: number; from: number; width: number } | null>(null);
  useEffect(() => {
    const onResize = () => setWindowWidth(window.innerWidth);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  const choose = (next: number) => {
    setPreferred(next);
    saveWidth(next);
  };
  const startResize = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    drag.current = { x: e.clientX, from: width, width };
    setDragging(true);
  };
  const resize = (e: PointerEvent<HTMLDivElement>) => {
    if (!drag.current) return;
    const next = clampWidth(drag.current.from + drag.current.x - e.clientX, window.innerWidth);
    if (next === drag.current.width) return;
    drag.current.width = next;
    setPreferred(next);
  };
  const endResize = () => {
    const done = drag.current;
    if (!done) return;
    drag.current = null;
    setDragging(false);
    if (done.width !== done.from) saveWidth(done.width);
  };
  const onResizeKey = (e: KeyboardEvent) => {
    const step = { ArrowLeft: 24, ArrowRight: -24 }[e.key];
    if (!step) return;
    e.preventDefault();
    choose(clampWidth(width + step, windowWidth));
  };

  if (!open) {
    return (
      <aside aria-label="파일" className="flex shrink-0 flex-col items-center border-l border-line bg-panel px-1 py-1.5">
        <button
          type="button"
          title="파일 열기"
          aria-label="파일 열기"
          aria-expanded={false}
          onClick={() => toggle(true)}
          className="rounded p-1.5 text-muted hover:bg-line/60 hover:text-text"
        >
          <FolderIcon />
        </button>
        {music && (
          <button
            type="button"
            title={music.title}
            aria-label={`재생 컨트롤 열기 · ${music.title}`}
            aria-expanded={false}
            onClick={() => toggle(true)}
            className="mt-auto flex w-8 flex-col items-center gap-1 rounded py-2 text-shell hover:bg-raised"
          >
            <span aria-hidden className="flex items-center gap-1">
              <span className="text-lg">♫</span>
              {music.paused ? "Ⅱ" : (
                <span className="flex h-3 items-end gap-px">
                  {[8, 12, 6].map((height, i) => (
                    <span key={height} className="w-0.5 rounded bg-current motion-safe:animate-pulse"
                      style={{ height, animationDelay: `${i * 300}ms` }} />
                  ))}
                </span>
              )}
            </span>
            <span className={`h-0.5 w-6 rounded-full bg-current ${music.paused ? "opacity-30" : ""}`} />
          </button>
        )}
      </aside>
    );
  }

  return (
    <aside
      className="slide-in relative flex shrink-0 flex-col border-l border-line bg-panel"
      style={{ width }}
      aria-label="파일"
    >
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label="패널 너비 조절"
        aria-valuenow={width}
        aria-valuemin={MIN_WIDTH}
        aria-valuemax={maxWidth(windowWidth)}
        tabIndex={0}
        title="드래그하여 너비 조절 · 더블클릭하면 기본 너비"
        onPointerDown={startResize}
        onPointerMove={resize}
        onPointerUp={endResize}
        onPointerCancel={endResize}
        onDoubleClick={() => choose(DEFAULT_WIDTH)}
        onKeyDown={onResizeKey}
        className="group absolute inset-y-0 -left-1 z-20 flex w-2 cursor-ew-resize touch-none justify-center select-none"
      >
        <span
          className={`w-0.5 transition-colors group-hover:bg-shell/70 ${dragging ? "bg-shell" : ""}`}
        />
      </div>
      <div className="flex items-center border-b border-line px-1">
        <h2 className="-mb-px border-b-2 border-shell px-3 py-2 font-normal text-text">파일</h2>
        <button
          type="button"
          title="파일 닫기"
          aria-label="파일 닫기"
          aria-expanded
          onClick={() => toggle(false)}
          className="ml-auto rounded px-2 py-1 text-muted hover:bg-line/60 hover:text-text"
        >
          ×
        </button>
      </div>
      <div className="min-h-0 flex-1">
        <FilePanel
          project={project}
          worktreeId={worktreeId}
          finderRoot={finderRoot}
          nodes={nodes}
          transfers={transfers}
          selected={selectedPath}
          onOpen={onOpenFile}
          onRefresh={onRefreshFiles}
          onOpenBrowserUrl={project.node_id === ownNodeId ? onOpenBrowserUrl : undefined}
        />
      </div>
      {(music || live.musicLoading || live.musicError) && <LiveMusicControls key={music?.trackId} live={live} />}
    </aside>
  );
}
