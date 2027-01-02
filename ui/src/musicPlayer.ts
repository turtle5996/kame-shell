import { clampMusicVolume } from "./preferences";

const RATE = 48_000;
const PREBUFFER = RATE * 0.8;
const HIGH_WATER = RATE * 2;
const FRAME_BYTES = 4; // Interleaved stereo s16le
const BLOCK_BYTES = (RATE / 20) * FRAME_BYTES;

// Each track owns a processor. Only consumed input frames release credit on the
// main thread, so even data in transit to the audio thread counts against the cap.
const PROCESSOR = `
registerProcessor("kame-music", class extends AudioWorkletProcessor {
  capacity = ${RATE * 3};
  ring = new Float32Array(this.capacity * 2);
  head = 0;
  size = 0;
  consumed = 0;
  phase = 0;
  step = ${RATE} / sampleRate;
  playing = false;
  paused = false;
  eof = false;
  stopped = false;

  constructor() {
    super();
    this.port.onmessage = ({ data }) => {
      if (data === "stop") this.stopped = true;
      else if (data === "end") this.eof = true;
      else if (data === "pause") this.paused = true;
      else if (data === "resume") this.paused = false;
      else {
        const view = new DataView(data);
        let tail = (this.head + this.size) % this.capacity;
        for (let i = 0; i < view.byteLength; i += 4) {
          this.ring[2 * tail] = view.getInt16(i, true) / 32768;
          this.ring[2 * tail + 1] = view.getInt16(i + 2, true) / 32768;
          tail = (tail + 1) % this.capacity;
        }
        this.size += view.byteLength / 4;
      }
    };
  }

  process(inputs, outputs) {
    if (this.stopped) return false;
    if (this.paused) return true;
    if (!this.playing && !this.eof && this.size < ${PREBUFFER}) return true;
    this.playing = true;
    const left = outputs[0][0], right = outputs[0][1];
    for (let i = 0; i < left.length; i++) {
      if (!this.size) {
        this.playing = false;
        break;
      }
      const a = this.head * 2;
      const b = this.size > 1 ? (a + 2) % this.ring.length : a;
      // Identity at 48 kHz. Interpolate if the browser forced its native rate.
      left[i] = this.ring[a] + this.phase * (this.ring[b] - this.ring[a]);
      right[i] = this.ring[a+1] + this.phase * (this.ring[b+1] - this.ring[a+1]);
      this.phase += this.step;
      const advance = Math.floor(this.phase);
      this.phase -= advance;
      const n = Math.min(this.size, advance);
      this.head = (this.head + n) % this.capacity;
      this.size -= n;
      this.consumed += n;
    }
    if (this.eof && !this.size) {
      this.port.postMessage("ended");
      return false;
    }
    if (this.consumed >= 2048) {
      this.port.postMessage(this.consumed);
      this.consumed = 0;
    }
    return true;
  }
});
`;

interface Sink {
  write: (block: ArrayBuffer) => void;
  pause: (paused: boolean) => void;
  end: () => void;
  dispose: () => void;
}

type Progress = (frames: number | "ended") => void;

function workletSink(context: AudioContext, gain: GainNode, progress: Progress, fail: (err: Error) => void): Sink {
  const node = new AudioWorkletNode(context, "kame-music", {
    numberOfInputs: 0, numberOfOutputs: 1, outputChannelCount: [2],
  });
  node.connect(gain);
  node.port.onmessage = (event) => progress(event.data);
  node.onprocessorerror = () => fail(new Error("오디오 처리 오류"));
  return {
    write: (block) => node.port.postMessage(block, [block]),
    pause(paused) {
      node.port.postMessage(paused ? "pause" : "resume");
      if (!paused && context.state !== "running") void context.resume().catch(() => {});
    },
    end: () => node.port.postMessage("end"),
    dispose() {
      node.port.onmessage = null;
      node.onprocessorerror = null;
      node.port.postMessage("stop");
      node.port.close();
      node.disconnect();
    },
  };
}

export function releaseSource(source: AudioBufferSourceNode) {
  source.onended = null;
  source.disconnect();
  source.buffer = null;
}

// Only used on engines without AudioWorklet. Suspending the dedicated context
// preserves the exact playback position, including already scheduled buffers.
function fallbackSink(context: AudioContext, gain: GainNode, progress: Progress): Sink {
  const sources = new Set<AudioBufferSourceNode>();
  const pending: ArrayBuffer[] = [];
  let frames = 0;
  let next = 0;
  let eof = false;
  const pump = () => {
    if (!eof && !sources.size && frames < PREBUFFER) return;
    for (const block of pending) {
      const view = new DataView(block);
      const length = block.byteLength / FRAME_BYTES;
      const buffer = context.createBuffer(2, length, RATE);
      for (let c = 0; c < 2; c++) {
        const channel = buffer.getChannelData(c);
        for (let i = 0; i < length; i++) channel[i] = view.getInt16(i * 4 + c * 2, true) / 32768;
      }
      const node = context.createBufferSource();
      node.buffer = buffer;
      node.connect(gain);
      sources.add(node);
      node.onended = () => {
        sources.delete(node);
        releaseSource(node);
        progress(eof && !sources.size ? "ended" : length);
      };
      next = Math.max(next, context.currentTime);
      node.start(next);
      next += length / RATE;
    }
    pending.length = frames = 0;
    if (eof && !sources.size) progress("ended");
  };
  return {
    write(block) {
      pending.push(block);
      frames += block.byteLength / FRAME_BYTES;
      pump();
    },
    pause(paused) {
      if (paused) void context.suspend().catch(() => {});
      else void context.resume().catch(() => {});
    },
    end() {
      eof = true;
      pump();
    },
    dispose() {
      for (const node of sources) {
        node.stop();
        releaseSource(node);
      }
      sources.clear();
      pending.length = 0;
    },
  };
}

interface MusicOptions {
  onEnded: (trackId: string) => void;
  onError?: (message: string) => void;
  onProgress?: (elapsedSecs: number, trackId: string) => void;
  speakerDeviceId?: string;
  volume?: number;
}

export function createMusicPlayer({ onEnded, onError, onProgress, speakerDeviceId, volume = 0.6 }: MusicOptions) {
  let context: AudioContext;
  try {
    context = new AudioContext({ sampleRate: RATE });
  } catch {
    context = new AudioContext();
  }
  // Unlock playback in the same user gesture as the voice context.
  void context.resume().catch(() => {});
  const output = context as AudioContext & { setSinkId?: (id: string) => Promise<void> };
  if (speakerDeviceId) void output.setSinkId?.(speakerDeviceId).catch(() => {});
  const gain = context.createGain();
  gain.connect(context.destination);
  let ducked = false;
  volume = clampMusicVolume(volume);
  let target = volume;
  gain.gain.value = target;
  function updateGain() {
    const value = volume * (ducked ? 0.15 : 1);
    if (value === target) return;
    gain.gain.setTargetAtTime(value, context.currentTime, value < target ? 0.025 : 0.25);
    target = value;
  }

  let closed = false;
  let moduleReady: Promise<boolean> | undefined;
  let url: string | undefined;
  async function loadModule() {
    if (!context.audioWorklet || typeof AudioWorkletNode === "undefined") return false;
    try {
      url = URL.createObjectURL(new Blob([PROCESSOR], { type: "text/javascript" }));
      await context.audioWorklet.addModule(url);
      return true;
    } catch {
      return false;
    }
  }

  let active: { stop(): void; pause(paused: boolean): void } | undefined;
  function play(streamUrl: string, trackId: string, title: string) {
    if (closed) return;
    active?.stop();
    void context.resume().catch(() => {});
    const abort = new AbortController();
    let sink: Sink | undefined;
    let paused = false;
    let buffered = 0;
    let playedFrames = 0;
    let lastReportedFrames = 0;
    let wake: (() => void) | undefined;
    const session = {
      stop() {
        active = undefined;
        abort.abort();
        wake?.();
        sink?.dispose();
      },
      pause(value: boolean) {
        if (paused === value) return;
        paused = value;
        sink?.pause(value);
        if (!value) wake?.();
      },
    };
    active = session;
    const fail = (err: unknown) => {
      if (active !== session) return;
      session.stop();
      onError?.(`${title} 재생 실패: ${err instanceof Error ? err.message : String(err)}`);
    };
    const progress: Progress = (frames) => {
      if (active !== session) return;
      if (frames === "ended") {
        session.stop();
        onEnded(trackId);
      } else {
        buffered -= frames;
        playedFrames += frames;
        if (playedFrames - lastReportedFrames >= RATE / 4) {
          lastReportedFrames = playedFrames;
          onProgress?.(playedFrames / RATE, trackId);
        }
        wake?.();
      }
    };
    async function stream() {
      const ready = await (moduleReady ??= loadModule());
      if (active !== session) return;
      sink = ready ? workletSink(context, gain, progress, fail) : fallbackSink(context, gain, progress);
      if (paused) sink.pause(true);
      const res = await fetch(streamUrl, { signal: abort.signal });
      if (!res.ok) {
        const detail = await res.json().catch(() => null);
        throw new Error(detail?.error || detail?.message || `HTTP ${res.status}`);
      }
      if (!res.body) throw new Error("오디오 스트림을 열지 못했습니다.");
      const reader = res.body.getReader();
      // Reblock arbitrary network fragments into 50 ms transfers, including
      // split stereo frames. Never enqueue an entire oversized response chunk.
      let block = new Uint8Array(BLOCK_BYTES);
      let filled = 0;
      let received = false;
      let chunk: Uint8Array | undefined;
      let offset = 0;
      try {
        while (active === session) {
          if (paused || buffered >= HIGH_WATER) {
            await new Promise<void>((resolve) => { wake = resolve; });
            wake = undefined;
            continue;
          }
          if (!chunk || offset === chunk.length) {
            const result = await reader.read();
            if (active !== session) return;
            if (result.done) break;
            chunk = result.value;
            offset = 0;
            continue;
          }
          const n = Math.min(block.length - filled, chunk.length - offset);
          block.set(chunk.subarray(offset, offset + n), filled);
          filled += n;
          offset += n;
          if (filled === block.length) {
            buffered += filled / FRAME_BYTES;
            received = true;
            sink.write(block.buffer);
            block = new Uint8Array(BLOCK_BYTES);
            filled = 0;
          }
        }
        if (active !== session) return;
        filled -= filled % FRAME_BYTES;
        if (filled) sink.write(block.buffer.slice(0, filled));
        else if (!received) throw new Error("받은 오디오 데이터가 없습니다.");
        sink.end();
      } finally {
        reader.releaseLock();
      }
    }
    void stream().catch(fail);
  }
  return {
    play,
    pause: () => active?.pause(true),
    resume: () => active?.pause(false),
    stop: () => active?.stop(),
    setVolume(value: number) {
      volume = clampMusicVolume(value);
      updateGain();
    },
    setSpeaker(id: string) {
      void output.setSinkId?.(id).catch(() => {});
    },
    setDucked(value: boolean) {
      ducked = value;
      updateGain();
    },
    close() {
      if (closed) return;
      closed = true;
      active?.stop();
      gain.disconnect();
      if (url) URL.revokeObjectURL(url);
      void context.close();
    },
  };
}
