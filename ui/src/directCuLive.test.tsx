import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, test, vi } from "vitest";
import * as api from "./api";
import { silentContext } from "./directCuRouter";
import { getPreferences, setPreferences } from "./preferences";
import { useLiveVoice, type LiveVoice } from "./useLiveVoice";

test("spectator calls reserve the microphone, send silent results, and resume PCM only when disabled", async () => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  const stop = vi.fn();
  const track = { stop };
  const getUserMedia = vi.fn(async () => ({ getTracks: () => [track], getAudioTracks: () => [track] }));
  vi.stubGlobal("navigator", { mediaDevices: { getUserMedia } });
  const node = { connect: vi.fn(), disconnect: vi.fn(), channelCount: 1 };
  const processor = { ...node, onaudioprocess: null as null | ((e: unknown) => void) };
  vi.stubGlobal("AudioContext", class {
    state = "running";
    currentTime = 0;
    sampleRate = 16000;
    destination = {};
    createGain = () => ({ ...node, gain: { value: 1 } });
    createAnalyser = () => ({ ...node, fftSize: 256 });
    createMediaStreamSource = () => node;
    createScriptProcessor = () => processor;
    addEventListener = vi.fn();
    resume = async () => {};
    close = async () => {};
  });
  const sent: { type: string }[] = [];
  let socket!: Socket;
  class Socket {
    static OPEN = 1;
    readyState = 1;
    bufferedAmount = 0;
    constructor() { socket = this; }
    onmessage!: (e: { data: string }) => void;
    onclose!: (e: { reason?: string }) => void;
    send(data: string) { sent.push(JSON.parse(data)); }
    close() {}
  }
  vi.stubGlobal("WebSocket", Socket);
  const url = vi.spyOn(api, "liveVoiceUrl").mockResolvedValue("ws://localhost/ws/voice/live");
  const root = createRoot(document.createElement("div"));
  let live!: LiveVoice;
  function Probe() {
    live = useLiveVoice({ deviceNodeId: "desk", directCuSupported: true });
    return null;
  }
  try {
    setPreferences({ directCuEnabled: true });
    await act(async () => root.render(<Probe />));
    await act(async () => live.start("gemini_live"));
    expect(url.mock.calls[0]?.[2], live.error).toBe(true);
    await act(async () => socket.onmessage({ data: '{"type":"ready"}' }));
    expect(getUserMedia).not.toHaveBeenCalled();
    const text = silentContext("창 열어", "성공");
    live.sendSilentContext(text);
    expect(sent.at(-1)).toEqual({ type: "silent_context", text });
    expect(sent.some((m) => m.type === "text")).toBe(false);
    await act(async () => setPreferences({ directCuEnabled: false }));
    expect(sent).toContainEqual({ type: "spectator_mode", active: false });
    expect(getUserMedia).toHaveBeenCalledOnce();
    const hear = processor.onaudioprocess!;
    const block = { inputBuffer: { numberOfChannels: 1, getChannelData: () => new Float32Array(3200) } };
    hear(block);
    expect(sent.at(-1)?.type).toBe("audio");
    await act(async () => setPreferences({ directCuEnabled: true }));
    expect(stop).toHaveBeenCalledOnce();
    hear(block);
    expect(sent.at(-1)).toEqual({ type: "spectator_mode", active: true });
    await act(async () => socket.onmessage({ data: '{"type":"direct_cu","active":false,"focus":false}' }));
    expect(getPreferences().directCuEnabled).toBe(false);
    await act(async () => socket.onmessage({ data: '{"type":"direct_cu","active":true,"focus":true}' }));
    expect(getPreferences().directCuEnabled).toBe(true);
    expect(getPreferences().directCuFocus).toBe(true);
    // Reconnect always resynchronizes spectator_mode on ready.
    vi.useFakeTimers();
    try {
      const beforeReconnect = sent.length;
      await act(async () => socket.onclose({ reason: "dropped" }));
      await act(async () => { await vi.advanceTimersByTimeAsync(600); });
      await act(async () => socket.onmessage({ data: '{"type":"ready"}' }));
      expect(sent.slice(beforeReconnect)).toContainEqual({ type: "spectator_mode", active: true });
    } finally {
      vi.useRealTimers();
    }
  } finally {
    act(() => root.unmount());
    setPreferences({ directCuEnabled: false, directCuFocus: false });
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  }
});

test("clients without local machineNodeId stay out of spectator mode and decline direct_cu", async () => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  const track = { stop: vi.fn() };
  const getUserMedia = vi.fn(async () => ({ getTracks: () => [track], getAudioTracks: () => [track] }));
  vi.stubGlobal("navigator", { mediaDevices: { getUserMedia } });
  const node = { connect: vi.fn(), disconnect: vi.fn(), channelCount: 1 };
  const processor = { ...node, onaudioprocess: null as null | ((e: unknown) => void) };
  vi.stubGlobal("AudioContext", class {
    state = "running";
    currentTime = 0;
    sampleRate = 16000;
    destination = {};
    createGain = () => ({ ...node, gain: { value: 1 } });
    createAnalyser = () => ({ ...node, fftSize: 256 });
    createMediaStreamSource = () => node;
    createScriptProcessor = () => processor;
    addEventListener = vi.fn();
    resume = async () => {};
    close = async () => {};
  });
  const sent: { type: string; active?: boolean }[] = [];
  let socket!: { onmessage: (e: { data: string }) => void };
  vi.stubGlobal("WebSocket", class {
    static OPEN = 1;
    readyState = 1;
    bufferedAmount = 0;
    constructor() { socket = this as unknown as { onmessage: (e: { data: string }) => void }; }
    onmessage!: (e: { data: string }) => void;
    send(data: string) { sent.push(JSON.parse(data)); }
    close() {}
  });
  const url = vi.spyOn(api, "liveVoiceUrl").mockResolvedValue("ws://localhost/ws/voice/live");
  const root = createRoot(document.createElement("div"));
  let live!: LiveVoice;
  function Probe() {
    live = useLiveVoice({ deviceNodeId: null, directCuSupported: false });
    return null;
  }
  try {
    setPreferences({ directCuEnabled: false, directCuFocus: false });
    await act(async () => root.render(<Probe />));
    await act(async () => live.start("gemini_live"));
    expect(url.mock.calls[0]?.[2]).toBe(false);
    expect(getUserMedia).toHaveBeenCalledOnce();
    await act(async () => socket.onmessage({ data: '{"type":"ready"}' }));
    await act(async () => socket.onmessage({ data: '{"type":"direct_cu","active":true,"focus":true}' }));
    expect(getPreferences().directCuEnabled).toBe(false);
    expect(sent.at(-1)).toEqual({ type: "spectator_mode", active: false });
  } finally {
    act(() => root.unmount());
    setPreferences({ directCuEnabled: false, directCuFocus: false });
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  }
});

test("hands-free speech routes actions silently and wakes Live by name", async () => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.useFakeTimers();
  const { useDirectCu } = await import("./useDirectCu");
  let engine!: Recognition;
  class Recognition {
    onresult!: (event: unknown) => void;
    onend!: () => void;
    start() { engine = this; }
    stop() { this.onend(); }
    abort = vi.fn();
  }
  vi.stubGlobal("SpeechRecognition", Recognition);
  const warm = vi.spyOn(api, "warmComputerUse").mockResolvedValue({ ok: true, warmed: true });
  const run = vi.spyOn(api, "runDirectComputerUse").mockResolvedValue({
    ok: true, summary: "성공", reflex: true, steered: false,
  });
  const live = { active: true, speaking: false, sendText: vi.fn(), sendSilentContext: vi.fn() } as unknown as LiveVoice;
  const settings = { language: "ko", stt_backend: "browser", live_character_name: "카메" } as import("./types").VoiceSettings;
  const abortTask = vi.fn(async () => {});
  const control = { current: () => abortTask };
  function Probe() {
    useDirectCu("desk", settings, live, [], control);
    return null;
  }
  const root = createRoot(document.createElement("div"));
  const say = async (transcript: string) => act(async () => {
    engine.onresult({ results: [[{ transcript }]] });
    await vi.advanceTimersByTimeAsync(800);
  });
  try {
    setPreferences({ directCuEnabled: true, directCuSound: false });
    await act(async () => root.render(<Probe />));
    await act(async () => { await vi.advanceTimersByTimeAsync(250); });
    expect(warm).toHaveBeenCalledWith("desk");
    await say("창 열어");
    expect(run).toHaveBeenCalledWith("desk", "창 열어", "voice");
    expect(live.sendSilentContext).toHaveBeenCalledWith(silentContext("창 열어", "성공"));
    await say("안녕");
    expect(live.sendText).not.toHaveBeenCalled();
    await say("카메야 안녕");
    expect(live.sendText).toHaveBeenCalledWith("카메야 안녕");
    await say("컴퓨터 유즈 그만해");
    expect(abortTask).toHaveBeenCalledOnce();
    expect(getPreferences().directCuEnabled).toBe(false);
    setPreferences({ directCuEnabled: true });
    await act(async () => { await vi.advanceTimersByTimeAsync(250); });
    live.speaking = true;
    await act(async () => root.render(<Probe />));
    expect(engine.abort).toHaveBeenCalled();
  } finally {
    act(() => root.unmount());
    setPreferences({ directCuEnabled: false, directCuSound: true });
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  }
});
