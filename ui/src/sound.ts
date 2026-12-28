/** Notification sounds, synthesized on the spot so that no audio files are shipped. */
export const SOUNDS = [
  { id: "off", label: "꺼짐", hint: "알림음을 재생하지 않습니다." },
  { id: "chime", label: "부드러운 차임", hint: "두 음이 올라가는 따뜻한 화음" },
  { id: "bell", label: "맑은 벨", hint: "길게 울리는 수정 같은 벨" },
  { id: "ping", label: "디지털 핑", hint: "짧고 또렷한 신호음" },
  { id: "cosmic", label: "우주 펄스", hint: "은하 허브를 닮은 몽환적인 울림" },
] as const;

export type SoundId = (typeof SOUNDS)[number]["id"];

export const isSoundId = (value: unknown): value is SoundId => SOUNDS.some((s) => s.id === value);

interface Tone {
  wave: OscillatorType;
  hz: number;
  /** Glides to this pitch while it sounds. */
  toHz?: number;
  /** In seconds, from the start of the sound. */
  at: number;
  attack: number;
  length: number;
  /** The peaks of one sound add up to less than 1, so it never clips. */
  peak: number;
}

const TONES: Record<Exclude<SoundId, "off">, readonly Tone[]> = {
  chime: [
    { wave: "sine", hz: 523.25, at: 0, attack: 0.015, length: 0.7, peak: 0.32 },
    { wave: "sine", hz: 1046.5, at: 0, attack: 0.015, length: 0.4, peak: 0.07 },
    { wave: "sine", hz: 783.99, at: 0.14, attack: 0.015, length: 0.95, peak: 0.32 },
    { wave: "sine", hz: 1567.98, at: 0.14, attack: 0.015, length: 0.5, peak: 0.07 },
  ],
  // The partials of a real bell are not whole multiples.
  bell: [
    { wave: "sine", hz: 1318.5, at: 0, attack: 0.004, length: 1.4, peak: 0.34 },
    { wave: "sine", hz: 2637, at: 0, attack: 0.004, length: 0.8, peak: 0.14 },
    { wave: "sine", hz: 3639, at: 0, attack: 0.004, length: 0.45, peak: 0.08 },
    { wave: "sine", hz: 7120, at: 0, attack: 0.004, length: 0.15, peak: 0.03 },
  ],
  ping: [
    { wave: "triangle", hz: 1760, toHz: 1174.7, at: 0, attack: 0.004, length: 0.1, peak: 0.36 },
    { wave: "sine", hz: 2349.3, at: 0.07, attack: 0.004, length: 0.16, peak: 0.3 },
  ],
  // Pairs slightly out of tune beat against each other, which shimmers.
  cosmic: [
    { wave: "sine", hz: 329.6, toHz: 440, at: 0, attack: 0.18, length: 1.5, peak: 0.26 },
    { wave: "sine", hz: 333.1, toHz: 444.5, at: 0, attack: 0.18, length: 1.5, peak: 0.26 },
    { wave: "triangle", hz: 880, at: 0.25, attack: 0.25, length: 1.3, peak: 0.08 },
    { wave: "triangle", hz: 886, at: 0.25, attack: 0.25, length: 1.3, peak: 0.08 },
  ],
};

/** Exponential ramps cannot reach 0; this is inaudible. */
const SILENCE = 0.0001;
const FADE = 0.03;
/** A sound that could not start by then no longer belongs to what it announces. */
const LATE_MS = 1_000;

let liveCall = false;
/** While a live call speaks the results itself, chimes would only talk over it. */
export const setLiveCallActive = (active: boolean) => void (liveCall = active);
export const isLiveCallActive = () => liveCall;

let context: AudioContext | undefined;
let playing: GainNode | undefined;
let idle: ReturnType<typeof setTimeout> | undefined;
let latest = 0;

/** A running context keeps the audio device awake, so it rests between sounds. */
function restAfter(audio: AudioContext, seconds: number) {
  clearTimeout(idle);
  idle = setTimeout(() => void audio.suspend().catch(() => undefined), seconds * 1000 + 300);
}

async function wake(): Promise<AudioContext> {
  clearTimeout(idle);
  if (!context || context.state === "closed") context = new AudioContext();
  if (context.state !== "running") await context.resume();
  return context;
}

function schedule(audio: AudioContext, tones: readonly Tone[], volume: number) {
  const start = audio.currentTime + 0.01;
  // A new sound takes over from the last one instead of piling up on it.
  playing?.gain.setTargetAtTime(0, audio.currentTime, FADE / 3);
  const master = audio.createGain();
  master.gain.value = volume;
  master.connect(audio.destination);
  playing = master;

  let left = tones.length;
  for (const { wave, hz, toHz, at, attack, length, peak } of tones) {
    const from = start + at;
    const until = from + length;
    const oscillator = audio.createOscillator();
    const envelope = audio.createGain();
    oscillator.type = wave;
    oscillator.frequency.setValueAtTime(hz, from);
    if (toHz) oscillator.frequency.exponentialRampToValueAtTime(toHz, until);
    envelope.gain.setValueAtTime(0, from);
    envelope.gain.linearRampToValueAtTime(peak, from + attack);
    envelope.gain.exponentialRampToValueAtTime(SILENCE, until);
    envelope.gain.linearRampToValueAtTime(0, until + 0.01);
    oscillator.connect(envelope).connect(master);
    oscillator.onended = () => {
      envelope.disconnect();
      if (--left > 0) return;
      master.disconnect();
      if (playing === master) playing = undefined;
    };
    oscillator.start(from);
    oscillator.stop(until + 0.02);
  }
  restAfter(audio, Math.max(...tones.map((t) => t.at + t.length)));
}

/** Plays a sound at a volume of 0 to 1. Without audio output it does nothing. */
export async function playNotificationSound(sound: SoundId, volume: number): Promise<void> {
  const level = Math.min(1, Math.max(0, volume));
  if (sound === "off" || !(level > 0)) return;
  const turn = ++latest;
  const asked = performance.now();
  try {
    const audio = await wake();
    if (turn === latest && performance.now() - asked < LATE_MS) schedule(audio, TONES[sound], level);
    else if (turn === latest) restAfter(audio, 0);
  } catch {
    // A missing sound must never get in the way of the work it announces.
  }
}

/**
 * WebViews stay silent until the user did something in the window, and answers
 * arrive without that. So the first click or key press prepares the audio.
 */
export function unlockSoundOnInput(): () => void {
  const events = ["pointerup", "keydown"] as const;
  const stop = () => events.forEach((name) => window.removeEventListener(name, unlock, true));
  const unlock = () => {
    stop();
    const turn = latest;
    wake().then(
      (audio) => {
        if (turn === latest) restAfter(audio, 0);
      },
      () => undefined,
    );
  };
  events.forEach((name) => window.addEventListener(name, unlock, true));
  return stop;
}
