import { act } from "react";
import { createRoot } from "react-dom/client";
import { beforeEach, expect, test, vi } from "vitest";
import type { ClientEvent } from "./types";
import { usePointerBridge } from "./pointerBridge";

const { request, invoke, server } = vi.hoisted(() => ({
  request: vi.fn(async () => {}),
  invoke: vi.fn(async (_command: string, _args?: unknown) => {}),
  server: {
    url: "https://desktop.test", token: "token",
    local_url: "https://desktop.test", local_token: "local-token", local_node_id: "own" as string | null,
  },
}));
let abort: () => void;
let receive: (event: ClientEvent) => void;
vi.mock("./api", () => ({
  CONNECT_TIMEOUT_MS: 1000,
  request,
  getConnectionInfo: () => server,
  onConnectionChange: () => () => {},
  onEvent: (listener: typeof receive) => { receive = listener; return () => {}; },
}));
vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => true, invoke }));
vi.mock("@tauri-apps/api/event", () => ({ 
  listen: async (name: string, listener: () => void) => {
    if (name === "kame://computer-abort") abort = listener;
    return () => {};
  },
}));

beforeEach(() => {
  request.mockClear();
  invoke.mockClear();
  server.url = server.local_url;
  server.local_node_id = "own";
});

test("reconnected desktop answers the displayed node challenge only", async () => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  const root = createRoot(document.createElement("div"));
  let pending: ReturnType<typeof usePointerBridge> = [];
  function Probe({ online }: { online: boolean }) {
    pending = usePointerBridge("desk", online);
    return null;
  }
  const show = (id: string) => receive({
    type: "computer.status",
    data: {
      node_id: "remote", state: "confirming", approval_id: id, confirm_prompt: "삭제할까요?",
      status_text: null, highlight_x: null, highlight_y: null, highlight_label: null,
    },
  });
  try {
    await act(async () => root.render(<Probe online />));
    act(() => show("old"));
    expect(pending[0]!.prompt).toBe("삭제할까요?");
    act(() => root.render(<Probe online={false} />));
    expect(pending).toHaveLength(0);
    act(() => root.render(<Probe online />));
    act(() => show("current"));
    await act(async () => pending[0]!.answer("approve"));
    expect(request).toHaveBeenCalledWith(
      { url: server.url, token: server.token }, "POST", "/nodes/remote/computer/control",
      { action: "approve", approval_id: "current" },
    );
    expect(pending).toHaveLength(0);
    act(() => receive({ type: "computer.status", data: {
      node_id: "remote", state: "idle", approval_id: null, confirm_prompt: null,
      status_text: "실행 실패", highlight_x: null, highlight_y: null, highlight_label: null,
    } }));
    expect(pending[0]!.prompt).toBe("실행 실패");
    act(() => pending[0]!.dismiss!());
    expect(pending).toHaveLength(0);
  } finally {
    act(() => root.unmount());
    vi.unstubAllGlobals();
  }
});

const status = (state: "running" | "confirming" | "aborted" | "idle", text: string | null = null, node = "desk"): ClientEvent => ({
  type: "computer.status",
  data: {
    node_id: node, state, approval_id: state === "confirming" ? "ask" : null,
    confirm_prompt: state === "confirming" ? "보낼까요?" : null, status_text: text,
    highlight_x: null, highlight_y: null, highlight_label: null,
  },
});

async function withBridge(run: (pending: () => ReturnType<typeof usePointerBridge>) => Promise<void>) {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  const root = createRoot(document.createElement("div"));
  let pending: ReturnType<typeof usePointerBridge> = [];
  function Probe() {
    pending = usePointerBridge("desk", true);
    return null;
  }
  try {
    await act(async () => root.render(<Probe />));
    await run(() => pending);
  } finally {
    await act(async () => root.unmount());
    vi.unstubAllGlobals();
  }
}

const own = { url: "https://desktop.test", token: "local-token" };
const main = { url: "https://desktop.test", token: "token" };
const fenced = [own, "POST", "/nodes/own/computer-use/fence", { reason: "local_esc" }];
const aborted = (server: object, node = "desk") =>
  [server, "POST", `/nodes/${node}/computer/control`, { action: "abort" }];

test.each(["running", "confirming"] as const)("Esc Esc while %s fences this computer, then aborts", async (state) => {
  await withBridge(async () => {
    await act(async () => receive(status(state, "작업 중")));
    // This is what starts the native key watcher.
    expect(invoke).toHaveBeenCalledWith("pointer_status", { payload: status(state, "작업 중").data });
    abort();
    // Both at once: neither waits for the other's answer.
    expect(request.mock.calls).toEqual([fenced, aborted(main)]);
  });
});

test("a failed fence does not keep the server from being told to abort", async () => {
  const log = vi.spyOn(console, "error").mockImplementation(() => {});
  await withBridge(async () => {
    await act(async () => receive(status("running")));
    request.mockRejectedValueOnce(new Error("offline"));
    await act(async () => abort());
    expect(request.mock.calls).toEqual([fenced, aborted(main)]);
    expect(log).toHaveBeenCalledTimes(1);
  });
  log.mockRestore();
});

test("Esc Esc still stops a task this page has not heard of", async () => {
  await withBridge(async () => {
    server.local_node_id = null;
    abort();
    expect(request.mock.calls).toEqual([
      [own, "POST", "/nodes/desk/computer-use/fence", { reason: "local_esc" }],
      aborted(main),
    ]);
  });
});

test("tasks of both servers are aborted, and one's end keeps the other watched", async () => {
  let socket!: { onmessage: (frame: { data: string }) => void };
  await withBridge(async () => {
    server.url = "https://hub.test";
    vi.stubGlobal("WebSocket", class {
      onmessage = () => {};
      constructor() { socket = this as never; }
      close() {}
    });
    // Any event that draws again makes the bridge listen to this computer's server too.
    await act(async () => receive(status("confirming")));
    await act(async () => receive(status("running", "허브")));
    await act(async () => socket.onmessage({ data: JSON.stringify(status("running", "로컬", "own")) }));
    abort();
    expect(request.mock.calls).toEqual([fenced, aborted({ ...main, url: server.url }), aborted(own, "own")]);

    await act(async () => socket.onmessage({ data: JSON.stringify(status("aborted", null, "own")) }));
    expect(invoke).toHaveBeenLastCalledWith("pointer_status", { payload: status("running", "허브").data });
    await act(async () => receive(status("idle")));
    expect(invoke).toHaveBeenLastCalledWith("pointer_status", { payload: status("idle").data });
  });
});

test.each(["running", "aborted", "idle"] as const)("an approval is gone once the task is %s", async (state) => {
  await withBridge(async (pending) => {
    await act(async () => receive(status("confirming")));
    expect(pending().map((a) => a.id)).toEqual(["ask"]);
    await act(async () => receive(status(state)));
    expect(pending()).toEqual([]);
  });
});
