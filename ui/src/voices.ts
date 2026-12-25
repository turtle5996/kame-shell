import type { LiveVoice, VoiceInfo, VoiceList } from "./types";

export const DEFAULT_RATE = 1.25;
export const MIN_RATE = 0.8;
export const MAX_RATE = 2;

/** A usable speech rate, whatever a server or the storage holds. */
export function speechRate(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value)
    ? Math.min(MAX_RATE, Math.max(MIN_RATE, Math.round(value * 100) / 100))
    : DEFAULT_RATE;
}

const text = (...values: unknown[]) =>
  values.find((v): v is string => typeof v === "string" && v.trim() !== "")?.trim();

const record = (value: unknown) =>
  (value && typeof value === "object" ? value : {}) as Record<string, unknown>;

/**
 * The voices the server knows, as one flat list. They come as a list with the
 * backend on each voice, or grouped by backend.
 */
export function toVoiceList(answer: unknown): VoiceList {
  const { voices: listed, voices_dir } = record(answer);
  const given = Array.isArray(answer) ? answer : (listed ?? []);
  const groups: [string | undefined, unknown][] = Array.isArray(given)
    ? [[undefined, given]]
    : Object.entries(record(given));
  const voices = groups.flatMap(([group, all]) =>
    (Array.isArray(all) ? all : []).flatMap((entry: unknown): VoiceInfo[] => {
      const v = typeof entry === "string" ? { id: entry } : record(entry);
      const id = text(v.id, v.voice_id, v.name);
      const backend = text(v.backend, v.tts_backend, v.engine, group);
      if (!id || !backend) return [];
      return [
        {
          id,
          name: text(v.name, v.label) ?? id,
          language: text(v.language, v.lang, v.locale) ?? "",
          backend,
          ...(v.installed === false && { installed: false }),
          ...(v.is_cloned === true && { is_cloned: true }),
          ...(v.has_preview === true && { has_preview: true }),
        },
      ];
    }),
  );
  return { voices, voices_dir: text(voices_dir) ?? null };
}

/** `ko`, `ko-KR` and `ko_KR`; a voice without a language may still say so in its name. */
export function isKorean({ id, name, language }: Pick<VoiceInfo, "id" | "name" | "language">): boolean {
  return /^ko(?:r|rean)?(?:[-_]|$)/i.test(language) || (!language && /(?:^|[^a-z])ko[-_]kr|한국어|korean/i.test(`${id} ${name}`));
}

/** Korean voices first, otherwise by language and name. Every voice is there once. */
export function sortVoices(voices: VoiceInfo[]): VoiceInfo[] {
  return [...new Map(voices.map((v) => [v.id, v])).values()].sort(
    (a, b) =>
      Number(isKorean(b)) - Number(isKorean(a)) ||
      a.language.localeCompare(b.language) ||
      a.name.localeCompare(b.name),
  );
}

const MAX_LIVE_VOICE_AGE = 40;

export function liveVoiceAge(description?: string | null): number | null {
  const match = /\b(\d+)-year-old\b/.exec(description ?? "");
  return match ? Number(match[1]) : null;
}

export function isLiveVoiceUnder40({ description }: Pick<LiveVoice, "description">): boolean {
  const age = liveVoiceAge(description);
  return age === null || age < MAX_LIVE_VOICE_AGE;
}

/** Short enough for a list: the name, the age and the region when it is not Seoul/Tokyo. */
export function liveVoiceLabel({ name, description }: LiveVoice): string {
  const age = liveVoiceAge(description);
  const region = /\bSpeaks (\w+) (?:Korean|Japanese)\b/.exec(description ?? "")?.[1];
  const dialect =
    region && region !== "Seoul" && region !== "Tokyo" && region !== "Standard"
      ? region === "Busan"
        ? "부산 말씨"
        : region === "Kansai"
          ? "간사이 말씨"
          : region === "Osaka"
            ? "오사카 말씨"
            : region
      : null;
  return [name, age !== null && `${age}세`, dialect].filter(Boolean).join(" · ");
}

/** By language and gender, and by name with 2 before 10. Voices aged 40+ and empty groups are left out. */
export function groupLiveVoices(voices: LiveVoice[]): [string, LiveVoice[]][] {
  const sorted = voices
    .filter(isLiveVoiceUnder40)
    .sort((a, b) => a.name.localeCompare(b.name, "en", { numeric: true }));
  const of = (v: LiveVoice) => {
    const lang = v.language?.toLowerCase().startsWith("ja") ? "일본어" : "한국어";
    const gender = v.gender?.toLowerCase();
    const role = gender === "female" ? "여성" : gender === "male" ? "남성" : "기타";
    return `${lang} · ${role}`;
  };
  return ["한국어 · 여성", "한국어 · 남성", "한국어 · 기타", "일본어 · 여성", "일본어 · 남성", "일본어 · 기타"]
    .map((label): [string, LiveVoice[]] => [label, sorted.filter((v) => of(v) === label)])
    .filter(([, some]) => some.length > 0);
}

/** Whether a Gemini Live model speaks with the voices of the extended library. */
export const hasVoiceLibrary = (model?: string | null) =>
  /^(models\/)?gemini-(live-1|4-live)(-|$)/.test(model?.trim() ?? "");
