import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { api } from "../api";
import { clampWidth, DEFAULT_WIDTH, loadWidth, maxWidth, MIN_WIDTH, saveWidth } from "../panelWidth";
import type { TabTarget } from "../openTabs";
import type { Node, Project } from "../types";
import type { Browser } from "../useBrowser";
import type { Transfers } from "../useTransfers";
import { BrowserPanel } from "./BrowserPanel";
import { FilePanel } from "./FilePanel";

interface Props {
  project: Project | null;
  /** The branch workspace whose files are shown; the main checkout when omitted. */
  worktreeId?: string | null;
  /** The folder of the files, if it can be shown in the Finder of this machine. */
  finderRoot: string | null;
  nodes: Node[];
  transfers: Transfers;
  browser: Browser;
  browserOpen: boolean;
  onBrowser: (open: boolean) => void;
  /** Path of the file on screen in the center. */
  selectedPath?: string;
  onOpenFile: (target: TabTarget) => void;
  onRefreshFiles: () => void;
}

/** Next to an open workspace: the project's files, the browser, or tabs for both. */
export function RightPanel(props: Props) {
  const { project, worktreeId, finderRoot, nodes, transfers, browser, browserOpen, onBrowser, selectedPath, onOpenFile, onRefreshFiles } = props;
  // Both tabs keep their content once opened, so a previewed app is not reloaded.
  const [used, setUsed] = useState(browserOpen);
  useEffect(() => {
    if (browserOpen) setUsed(true);
  }, [browserOpen]);

  /** The server this window talks to. It can only show pages from its own disk. */
  const [ownNodeId, setOwnNodeId] = useState<string>();
  const hasProject = project !== null;
  useEffect(() => {
    if (!hasProject) return;
    let stale = false;
    // Without an answer, pages are just not offered to the browser.
    api.ownNode().then((node) => stale || setOwnNodeId(node.id), () => undefined);
    return () => {
      stale = true;
    };
  }, [hasProject]);
  const { setMode, setLiveUrl } = browser;
  const openBrowserUrl = useCallback(
    (url: string) => {
      setMode("live");
      setLiveUrl(url);
      onBrowser(true);
    },
    [setMode, setLiveUrl, onBrowser],
  );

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

  const tab = (label: string, selected: boolean, open: boolean) => (
    <button
      type="button"
      aria-pressed={selected}
      onClick={() => onBrowser(open)}
      className={`-mb-px border-b-2 px-3 py-2 ${
        selected ? "border-shell text-text" : "border-transparent text-muted hover:text-text"
      }`}
    >
      {label}
    </button>
  );

  return (
    <aside
      className="slide-in relative flex shrink-0 flex-col border-l border-line bg-panel"
      style={{ width }}
      aria-label={browserOpen ? "브라우저" : "파일"}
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
        {project && tab("파일", !browserOpen, false)}
        {project ? (
          tab("브라우저", browserOpen, true)
        ) : (
          <>
            <h2 className="flex-1 px-2 py-2 font-semibold">브라우저</h2>
            <button
              type="button"
              aria-label="브라우저 패널 닫기"
              onClick={() => onBrowser(false)}
              className="size-7 rounded-md text-muted hover:bg-raised hover:text-text"
            >
              ✕
            </button>
          </>
        )}
      </div>
      {project && (
        <div className="min-h-0 flex-1" hidden={browserOpen}>
          <FilePanel
            project={project}
            worktreeId={worktreeId}
            finderRoot={finderRoot}
            nodes={nodes}
            transfers={transfers}
            selected={selectedPath}
            onOpen={onOpenFile}
            onRefresh={onRefreshFiles}
            onOpenBrowserUrl={project.node_id === ownNodeId ? openBrowserUrl : undefined}
          />
        </div>
      )}
      {(used || browserOpen) && (
        <div className="min-h-0 flex-1" hidden={!browserOpen}>
          <BrowserPanel browser={browser} visible={browserOpen} />
        </div>
      )}
    </aside>
  );
}
