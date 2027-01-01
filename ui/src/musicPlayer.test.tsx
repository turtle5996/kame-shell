import { afterEach, expect, test, vi } from "vitest";
import { createMusicPlayer } from "./musicPlayer";

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const pcm = (frames: number) => {
  const data = new Int16Array(frames * 2);
  for (let i = 0; i < frames; i++) {
    data[i * 2] = i % 16384;
    data[i * 2 + 1] = -16384;
  }
  return new Uint8Array(data.buffer);
};

function setup(chunks: Uint8Array[], worklet = true) {
  const ended = vi.fn();
  const error = vi.fn();
  const read = vi.fn(async () => {
    const value = chunks.shift();
    return { done: !value, value };
  });
  const releaseLock = vi.fn();
  const fetch = vi.fn(async (_url: string, _opts: { signal: AbortSignal }) =>
    ({ ok: true, body: { getReader: () => ({ read, releaseLock }) } }));
  vi.stubGlobal("fetch", fetch);

  // Execute the actual inline processor, routing messages synchronously so the
  // test controls precisely when each render quantum consumes stream credit.
  let code: Blob;
  const revoke = vi.fn();
  vi.stubGlobal("URL", class extends URL {
    static createObjectURL(blob: Blob) { code = blob; return "blob:music"; }
    static revokeObjectURL = revoke;
  });
  type Port = { onmessage?: (e: { data: unknown }) => void; postMessage: (data: unknown) => void };
  type Processor = { port: Port; process(inputs: never[], outputs: Float32Array[][]): boolean };
  let ProcessorClass: new () => Processor;
  let processor: Processor;
  const port = {
    onmessage: null as Port["onmessage"] | null,
    postMessage: (data: unknown) => processor.port.onmessage?.({ data }),
    close: vi.fn(),
  };
  const disconnect = vi.fn();
  vi.stubGlobal("AudioWorkletNode", class {
    port = port;
    connect = vi.fn();
    disconnect = disconnect;
    constructor() { processor = new ProcessorClass(); }
  });
  const addModule = async () => {
    const register = (_name: string, value: typeof ProcessorClass) => { ProcessorClass = value; };
    class Base {
      port = { postMessage: (data: unknown) => port.onmessage?.({ data }) };
    }
    new Function("registerProcessor", "AudioWorkletProcessor", "sampleRate", await code.text())(register, Base, 48000);
  };
  const render = (frames: number) => {
    const left = new Float32Array(frames);
    const right = new Float32Array(frames);
    const running = processor.process([], [[left, right]]);
    return { left, right, running };
  };
  const gain = { connect: vi.fn(), disconnect: vi.fn(), gain: { value: 0, setTargetAtTime: vi.fn() } };
  const source = () => ({
    start: vi.fn(), stop: vi.fn(), disconnect: vi.fn(), connect: vi.fn(),
    onended: null as (() => void) | null, buffer: null as unknown,
  });
  const context = {
    currentTime: 0, audioWorklet: worklet ? { addModule } : undefined,
    createGain: () => gain, resume: vi.fn(async () => {}), suspend: vi.fn(), close: vi.fn(),
    createBuffer: vi.fn((_: number, n: number) => ({ getChannelData: () => new Float32Array(n) })),
    createBufferSource: vi.fn(source),
  };
  const audioContext = vi.fn(function () { return context; });
  vi.stubGlobal("AudioContext", audioContext);
  const player = createMusicPlayer({ onEnded: ended, onError: error });
  player.play("stream", "track", "음악");
  return { audioContext, context, port, render, gain, read, releaseLock, player, ended, error, revoke, disconnect, fetch };
}

afterEach(() => vi.unstubAllGlobals());

test("48 kHz stereo ring bounds reads, wraps without overwriting, pauses, drains and cleans up", async () => {
  const chunk = pcm(168000);
  const s = setup([chunk.subarray(0, 3), chunk.subarray(3), pcm(1200)]);
  await tick();
  expect(s.audioContext).toHaveBeenCalledWith({ sampleRate: 48000 });
  expect(s.error).not.toHaveBeenCalled();
  expect(s.read).toHaveBeenCalledTimes(2);
  expect(s.context.createBuffer).not.toHaveBeenCalled();
  expect(s.context.createBufferSource).not.toHaveBeenCalled();
  s.player.pause();
  expect(s.render(128).right[0]).toBe(0);
  s.player.resume();
  const first = s.render(96000);
  expect(first.left[313]).toBe(313 / 32768);
  expect(first.right[95999]).toBe(-0.5);
  await tick();
  expect(s.read).toHaveBeenCalledTimes(4);
  expect(s.ended).not.toHaveBeenCalled();
  const last = s.render(73200);
  expect(last.left[60000]).toBe((156000 % 16384) / 32768);
  expect(last.left[73199]).toBe(1199 / 32768);
  expect(last.running).toBe(false);
  expect(s.ended).toHaveBeenCalledExactlyOnceWith("track");
  expect(s.port.onmessage).toBeNull();
  expect(s.port.close).toHaveBeenCalledOnce();
  expect(s.disconnect).toHaveBeenCalledOnce();
  s.player.close();
  expect(s.context.close).toHaveBeenCalledOnce();
  expect(s.gain.disconnect).toHaveBeenCalledOnce();
  expect(s.revoke).toHaveBeenCalledWith("blob:music");
});

test("prebuffers until 0.8 s, and abort wakes a reader blocked on credit", async () => {
  const s = setup([pcm(24000), pcm(72000)]);
  let allow!: () => void;
  const wait = new Promise<void>((resolve) => { allow = resolve; });
  const read = s.read.getMockImplementation()!;
  s.read.mockImplementationOnce(read).mockImplementationOnce(async () => { await wait; return read(); });
  await tick();
  expect(s.render(128).right[0]).toBe(0);
  allow();
  await tick();
  expect(s.render(128).right[0]).toBe(-0.5);
  expect(s.read).toHaveBeenCalledTimes(2);
  s.player.setDucked(true);
  s.player.setVolume(1);
  expect(s.gain.gain.setTargetAtTime).toHaveBeenLastCalledWith(0.15, 0, 0.25);
  s.player.setDucked(false);
  expect(s.gain.gain.setTargetAtTime).toHaveBeenLastCalledWith(1, 0, 0.25);
  s.player.close();
  await tick();
  expect(s.fetch.mock.calls[0]![1].signal.aborted).toBe(true);
  expect(s.releaseLock).toHaveBeenCalledOnce();
  expect(s.ended).not.toHaveBeenCalled();
  expect(s.error).not.toHaveBeenCalled();
});

test("short final audio bypasses prebuffer and fallback sources release buffers on end and stop", async () => {
  const s = setup([pcm(42)], false);
  await tick();
  const node = s.context.createBufferSource.mock.results[0]!.value;
  expect(node.buffer).not.toBeNull();
  node.onended();
  expect(node.buffer).toBeNull();
  expect(node.onended).toBeNull();
  expect(node.disconnect).toHaveBeenCalledOnce();
  expect(s.ended).toHaveBeenCalledExactlyOnceWith("track");
  s.read.mockResolvedValueOnce({ done: false, value: pcm(128) });
  s.player.play("stream", "second", "다음");
  await tick();
  const second = s.context.createBufferSource.mock.results[1]!.value;
  s.player.stop();
  expect(second.stop).toHaveBeenCalledOnce();
  expect(second.disconnect).toHaveBeenCalledOnce();
  expect(second.buffer).toBeNull();
  expect(second.onended).toBeNull();
  expect(s.ended).toHaveBeenCalledOnce();
  s.player.close();
});

test("replacing a paused track discards its pending data without advancing the playlist", async () => {
  const s = setup([pcm(96000), pcm(20)]);
  await tick();
  s.player.pause();
  s.player.play("other", "new", "새 곡");
  await tick();
  expect(s.fetch.mock.calls[0]![1].signal.aborted).toBe(true);
  expect(s.disconnect).toHaveBeenCalledOnce();
  expect(s.ended).not.toHaveBeenCalled();
  expect(s.render(128).right[19]).toBe(-0.5);
  expect(s.ended).toHaveBeenCalledExactlyOnceWith("new");
  s.player.close();
});
