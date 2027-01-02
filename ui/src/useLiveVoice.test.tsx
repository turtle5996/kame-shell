import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, test, vi } from "vitest";
import * as api from "./api";
import { setPreferences } from "./preferences";
import { useLiveVoice, type LiveVoice } from "./useLiveVoice";

test("the log shows where a running request goes", async () => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  const node = { connect: vi.fn(), disconnect: vi.fn(), gain: { value: 1 } };
  vi.stubGlobal("AudioContext", class {
    state = "running";
    currentTime = 0;
    sampleRate = 16000;
    destination = {};
    createGain = () => node;
    createAnalyser = () => ({ ...node, fftSize: 256 });
    addEventListener = vi.fn();
    resume = async () => {};
    close = async () => {};
  });
  let socket!: { onmessage: (e: { data: string }) => void };
  vi.stubGlobal("WebSocket", class {
    static OPEN = 1;
    readyState = 1;
    bufferedAmount = 0;
    onmessage!: (e: { data: string }) => void;
    constructor() { socket = this; }
    send() {}
    close() {}
  });
  vi.spyOn(api, "liveVoiceUrl").mockResolvedValue("ws://localhost/ws/voice/live");
  const root = createRoot(document.createElement("div"));
  let live!: LiveVoice;
  function Probe() {
    live = useLiveVoice({ deviceNodeId: "desk", directCuSupported: true });
    return null;
  }
  const tell = (event: object) => act(async () => socket.onmessage({ data: JSON.stringify(event) }));
  try {
    // A spectator call leaves the microphone alone.
    setPreferences({ directCuEnabled: true });
    await act(async () => root.render(<Probe />));
    await act(async () => live.start("gemini_live"));
    await tell({ type: "ready" });
    const tool = { type: "tool_status", name: "kame_ask_node" };
    await tell({ ...tool, status: "running", summary: "bicycle-factory에 요청 중…" });
    await tell({ ...tool, status: "running" });
    await tell({ ...tool, status: "done", summary: "끝" });
    expect(live.log.map((line) => line.text)).toEqual(["bicycle-factory에 요청 중…", "실행 중…", "끝"]);
  } finally {
    act(() => root.unmount());
    setPreferences({ directCuEnabled: false });
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  }
});
