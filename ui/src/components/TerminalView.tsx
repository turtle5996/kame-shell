import { FitAddon } from "@xterm/addon-fit";
import { Terminal, type ITheme } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { useEffect, useRef, useState } from "react";
import { api } from "../api";

interface Props {
  nodeId: string;
  nodeName: string;
  /** The shell starts in its folder; in the home folder of the server without one. */
  projectId?: string;
  worktreeId?: string;
  /** Whether it is on screen. It stays mounted behind other tabs, so what runs in it carries on. */
  active: boolean;
  /** Takes the keyboard whenever this changes. */
  focusRequest?: number;
  /** Shown as a button when the terminal has no tab to close it with. */
  onClose?: () => void;
  closeLabel?: string;
}

type ServerFrame =
  | { type: "ready"; node_id: string; shell: string; cwd: string }
  | { type: "output"; data: string }
  | { type: "exit"; code: number | null }
  | { type: "error"; message: string };

type Status = "connecting" | "connected" | "disconnected" | "exited";

const STATUS: Record<Status, { label: string; dot: string }> = {
  connecting: { label: "연결 중", dot: "bg-amber-400" },
  connected: { label: "연결됨", dot: "bg-emerald-500" },
  disconnected: { label: "연결 끊김", dot: "bg-danger" },
  exited: { label: "종료됨", dot: "bg-muted/60" },
};

const THEME: ITheme = {
  background: "#0b0e11",
  foreground: "#e5e7eb",
  cursor: "#10b981",
  cursorAccent: "#0b0e11",
  selectionBackground: "#1e293b",
};
const FONT = 'ui-monospace, "SF Mono", Menlo, Monaco, Consolas, monospace';
const MAC = /Mac/.test(navigator.platform);
const RECONNECT_HINT = "'다시 연결'을 누르면 새 셸이 열립니다";

const BUTTON = "shrink-0 rounded-md px-2 py-0.5 text-muted hover:bg-raised hover:text-text";

/** False for keys that are not meant for the shell. */
function isForShell(term: Terminal, e: KeyboardEvent): boolean {
  if (!e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return true;
  // Opens the terminal of a workspace.
  if (e.code === "Backquote") return false;
  // Elsewhere than on a Mac, copy and paste share Ctrl with the shell.
  return MAC || !(e.code === "KeyV" || (e.code === "KeyC" && term.hasSelection()));
}

/** A line of our own between what the shell has written. */
function note(term: Terminal, text: string, color: number) {
  // What is still being written may switch screens, so look once that is done.
  term.write("", () => {
    // Full-screen programs such as htop leave their own screen open when cut off.
    const leave = term.buffer.active.type === "alternate" ? "\x1b[?1049l" : "";
    term.write(`${leave}\x1b[0m\r\n\x1b[${color}m[${text.replace(/\r?\n/g, "\r\n")}]\x1b[0m\r\n`);
  });
}

/** An interactive shell on a server. Unmounting it ends the shell. */
export function TerminalView(props: Props) {
  const { nodeId, nodeName, projectId, worktreeId, active, focusRequest, onClose, closeLabel = "닫기" } = props;
  const host = useRef<HTMLDivElement>(null);
  const terminal = useRef<Terminal>(null);
  const [status, setStatus] = useState<Status>("connecting");
  const [shell, setShell] = useState<{ shell: string; cwd: string }>();
  /** Grows with every reconnect. */
  const [attempt, setAttempt] = useState(0);
  // Text cannot be measured while hidden, so it starts when it is first seen.
  const [started, setStarted] = useState(active);
  if (active && !started) setStarted(true);

  useEffect(() => {
    if (!started) return;
    const element = host.current!;
    const term = new Terminal({
      theme: THEME,
      fontFamily: FONT,
      fontSize: 13,
      cursorBlink: true,
      scrollback: 10_000,
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.attachCustomKeyEventHandler((e) => isForShell(term, e));
    term.open(element);
    const resize = () => {
      // Behind another tab it has no size; the shell keeps the last one.
      if (element.clientWidth > 0 && element.clientHeight > 0) fit.fit();
    };
    resize();
    const observer = new ResizeObserver(resize);
    observer.observe(element);
    terminal.current = term;
    return () => {
      observer.disconnect();
      terminal.current = null;
      term.dispose();
    };
  }, [started]);

  useEffect(() => {
    const term = terminal.current;
    if (!started || !term) return;
    term.reset();
    setStatus("connecting");
    setShell(undefined);

    const url = api.terminalWsUrl(nodeId, { projectId, worktreeId, cols: term.cols, rows: term.rows });
    if (!url) {
      setStatus("disconnected");
      note(term, `서버에 연결되어 있지 않습니다 — ${RECONNECT_HINT}`, 31);
      return;
    }
    const ws = new WebSocket(url);
    /** Set once nothing more is expected from this connection. */
    let done = false;
    let ready = false;
    const send = (frame: object) => {
      if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify(frame));
    };
    const sendSize = () => send({ type: "resize", cols: term.cols, rows: term.rows });
    const input = term.onData((data) => send({ type: "input", data }));
    const resized = term.onResize(sendSize);

    ws.onmessage = (event) => {
      if (done) return;
      const frame = JSON.parse(event.data) as ServerFrame;
      switch (frame.type) {
        case "ready":
          ready = true;
          setStatus("connected");
          setShell({ shell: frame.shell, cwd: frame.cwd });
          // The window may have been resized since the connection was asked for.
          sendSize();
          break;
        case "output":
          term.write(frame.data);
          break;
        case "error":
          note(term, `오류: ${frame.message}`, 31);
          break;
        case "exit":
          done = true;
          setStatus("exited");
          note(term, `세션 종료 (코드 ${frame.code ?? "?"}) — ${RECONNECT_HINT}`, 37);
          ws.close();
      }
    };
    ws.onclose = () => {
      if (done) return;
      done = true;
      setStatus("disconnected");
      note(term, `${ready ? "연결이 끊어졌습니다" : "터미널에 연결하지 못했습니다"} — ${RECONNECT_HINT}`, 33);
    };
    return () => {
      done = true;
      input.dispose();
      resized.dispose();
      ws.close();
    };
  }, [started, attempt, nodeId, projectId, worktreeId]);

  useEffect(() => {
    if (active) terminal.current?.focus();
  }, [active, focusRequest]);

  return (
    <section
      className={`min-h-0 flex-1 flex-col bg-[#0b0e11] ${active ? "flex" : "hidden"}`}
      aria-label={`${nodeName} 터미널`}
    >
      <header className="flex shrink-0 items-center gap-2 border-b border-line bg-panel px-3 py-1 text-xs">
        {onClose && (
          <button type="button" onClick={onClose} title="터미널 닫기 · 실행 중인 셸이 종료됩니다" className={BUTTON}>
            {closeLabel}
          </button>
        )}
        <span
          role="status"
          aria-label={STATUS[status].label}
          title={STATUS[status].label}
          className={`size-2 shrink-0 rounded-full ${STATUS[status].dot}`}
        />
        <span className="max-w-48 shrink-0 truncate rounded border border-line bg-raised px-1.5 leading-5 font-semibold">
          {nodeName}
        </span>
        {shell && (
          <span
            title={`${shell.shell}\n${shell.cwd}`}
            className="selectable min-w-0 truncate font-mono text-[11px] text-muted"
          >
            {shell.shell.split(/[/\\]/).at(-1)} · {shell.cwd}
          </span>
        )}
        <div className="ml-auto flex shrink-0 gap-1">
          <button
            type="button"
            title={status === "connected" ? "지금 셸을 종료하고 새로 엽니다" : "새 셸을 엽니다"}
            onClick={() => {
              setAttempt((n) => n + 1);
              terminal.current?.focus();
            }}
            className={BUTTON}
          >
            다시 연결
          </button>
          <button
            type="button"
            title="화면과 스크롤 기록 지우기"
            onClick={() => {
              terminal.current?.clear();
              terminal.current?.focus();
            }}
            className={BUTTON}
          >
            지우기
          </button>
        </div>
      </header>
      {/* The space around it is outside, as the measured element must have none. */}
      <div className="min-h-0 flex-1 py-1.5 pl-3">
        <div ref={host} className="size-full overflow-hidden" />
      </div>
    </section>
  );
}
