import { invoke, isTauri } from "@tauri-apps/api/core";

const INTERVAL_MS = 1000;
const MAX_HEIGHT = 480;
const JPEG_QUALITY = 0.65;

export interface Frame {
  mime_type: string;
  data: string;
}

interface Options {
  /** Whether a frame can be sent now; none is captured otherwise. */
  ready: () => boolean;
  send: (frame: Frame) => void;
  /** Sharing stopped by itself, with what went wrong unless the user ended it. */
  onStop: (error?: string) => void;
}

interface Source {
  grab: () => Promise<Frame | null>;
  close: () => void;
}

const nativeSource = (): Source => ({
  grab: async () => {
    const shot = await invoke<{ mime_type: string; data_base64: string }>("capture_screen_frame", { maxHeight: MAX_HEIGHT });
    return { mime_type: shot.mime_type, data: shot.data_base64 };
  },
  close: () => {},
});

async function browserSource(onEnded: () => void): Promise<Source> {
  if (!navigator.mediaDevices?.getDisplayMedia) throw new Error("이 브라우저는 화면 공유를 지원하지 않습니다.");
  const stream = await navigator.mediaDevices.getDisplayMedia({
    video: { height: { ideal: MAX_HEIGHT }, frameRate: { ideal: 1, max: 2 } },
    audio: false,
  });
  const close = () => stream.getTracks().forEach((track) => track.stop());
  stream.getVideoTracks().forEach((track) => (track.onended = onEnded));
  const video = document.createElement("video");
  video.muted = true;
  video.srcObject = stream;
  try {
    await video.play();
  } catch (e) {
    close();
    throw e;
  }
  const canvas = document.createElement("canvas");
  return {
    close,
    grab: async () => {
      const { videoWidth, videoHeight } = video;
      if (!videoWidth || !videoHeight) return null;
      canvas.height = Math.min(MAX_HEIGHT, videoHeight);
      canvas.width = Math.max(1, Math.round((videoWidth * canvas.height) / videoHeight));
      canvas.getContext("2d")!.drawImage(video, 0, 0, canvas.width, canvas.height);
      const url = canvas.toDataURL("image/jpeg", JPEG_QUALITY);
      return { mime_type: "image/jpeg", data: url.slice(url.indexOf(",") + 1) };
    },
  };
}

/** Sends a frame of the screen every second until the returned function is called. */
export function shareScreen({ ready, send, onStop }: Options): () => void {
  let stopped = false;
  let timer = 0;
  let source: Source | undefined;
  const stop = () => {
    stopped = true;
    clearTimeout(timer);
    source?.close();
  };
  const finish = (error?: string) => {
    if (stopped) return;
    stop();
    onStop(error);
  };
  const fail = (e: unknown) => {
    const reason = e instanceof Error ? e.message : String(e);
    finish(`화면을 공유할 수 없습니다. 화면 기록(공유) 권한을 확인한 뒤 다시 요청하세요. (${reason})`);
  };
  // The next one is only timed once this one is done, so they never overlap.
  const tick = async () => {
    if (stopped || !source) return;
    const started = performance.now();
    if (ready()) {
      const frame = await source.grab();
      if (stopped) return;
      if (frame && ready()) send(frame);
    }
    timer = window.setTimeout(() => void tick().catch(fail), Math.max(0, INTERVAL_MS - (performance.now() - started)));
  };
  const run = async () => {
    const opened = isTauri() ? nativeSource() : await browserSource(() => finish());
    // Stopped while the user was still choosing what to share.
    if (stopped) return opened.close();
    source = opened;
    await tick();
  };
  run().catch(fail);
  return stop;
}
