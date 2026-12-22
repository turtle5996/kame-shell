import type { VoiceInfo, VoiceList } from "./types";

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
