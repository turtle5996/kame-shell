import { invoke } from "@tauri-apps/api/core";

/** A character saved in the app's data folder. */
export interface CharacterEntry {
  id: string;
  name: string;
  kind: "image" | "live2d";
  /** Image file, or the .model3.json, relative to the character's folder. */
  entry: string;
  sizeBytes: number;
}

export interface CharacterLibrary {
  items: CharacterEntry[];
  hasCubismCore: boolean;
}

const isWindows = () => typeof navigator !== "undefined" && /windows/i.test(navigator.userAgent ?? "");

/** Where the app serves the characters from. */
export const protocolBase = (): string => (isWindows() ? "http://kamechar.localhost" : "kamechar://localhost");

let coreVersion = 0;
const coreListeners = new Set<() => void>();

export const getCubismCoreVersion = (): number => coreVersion;

export const subscribeCubismCore = (listener: () => void): (() => void) => {
  coreListeners.add(listener);
  return () => {
    coreListeners.delete(listener);
  };
};

export function notifyCubismCoreChanged(): void {
  coreVersion += 1;
  for (const listener of coreListeners) listener();
}

export const cubismCoreUrl = (version = coreVersion): string =>
  `${protocolBase()}/core/live2dcubismcore.min.js${version > 0 ? `?v=${version}` : ""}`;

export const characterAssetUrl = (entry: Pick<CharacterEntry, "id" | "entry">): string =>
  `${protocolBase()}/models/${encodeURIComponent(entry.id)}/${entry.entry.split("/").map(encodeURIComponent).join("/")}`;

/** The file's bytes in base64, without the data: prefix. */
export function fileToBase64(file: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const url = String(reader.result);
      resolve(url.slice(url.indexOf(",") + 1));
    };
    reader.onerror = () => reject(reader.error ?? new Error("파일을 읽지 못했습니다."));
    reader.readAsDataURL(file);
  });
}

export const listCharacters = () => invoke<CharacterLibrary>("characters_list");

export async function importImageFile(file: File): Promise<CharacterEntry> {
  const dot = file.name.lastIndexOf(".");
  const ext = (dot > 0 ? file.name.slice(dot + 1) : file.type.split("/")[1] ?? "png").toLowerCase();
  const name = dot > 0 ? file.name.slice(0, dot) : file.name;
  return invoke<CharacterEntry>("characters_import_image", { name, ext, dataBase64: await fileToBase64(file) });
}

const relPath = (file: File) => (file.webkitRelativePath || file.name).replace(/\\/g, "/");

/** The path of each file below the folder the user picked. */
export function stripCommonFolder(paths: string[]): string[] {
  const split = paths.map((p) => p.split("/").filter(Boolean));
  const first = split[0]?.[0];
  const shared = first !== undefined && split.every((parts) => parts.length > 1 && parts[0] === first);
  return split.map((parts) => (shared ? parts.slice(1) : parts).join("/"));
}

export type ImportProgress = (done: number, total: number) => void;

/** Copies a Live2D Cubism 4 model folder into the app. */
export async function importLive2DFolder(files: FileList | File[], onProgress?: ImportProgress): Promise<CharacterEntry> {
  const all = Array.from(files);
  const paths = stripCommonFolder(all.map(relPath));
  const items = all
    .map((file, i) => ({ file, path: paths[i] ?? file.name }))
    .filter(({ path }) => !path.split("/").some((part) => part.startsWith(".")));
  const models = items
    .filter(({ path }) => path.toLowerCase().endsWith(".model3.json"))
    .sort((a, b) => a.path.split("/").length - b.path.split("/").length);
  const model = models[0];
  if (!model) throw new Error(".model3.json 파일이 없습니다. Cubism 4 모델 폴더를 선택하세요.");
  const top = all[0] ? relPath(all[0]).split("/")[0] : "";
  const fallback = model.file.name.replace(/\.model3\.json$/i, "");
  const name = top && top !== model.file.name ? top : fallback;

  const created = await invoke<CharacterEntry>("characters_create_live2d", { name, entry: model.path });
  try {
    onProgress?.(0, items.length);
    for (const [i, { file, path }] of items.entries()) {
      await invoke("characters_write_file", { id: created.id, relPath: path, dataBase64: await fileToBase64(file) });
      onProgress?.(i + 1, items.length);
    }
    return await invoke<CharacterEntry>("characters_finalize_live2d", { id: created.id });
  } catch (err) {
    await deleteCharacter(created.id).catch(() => {});
    throw err;
  }
}

export const deleteCharacter = (id: string) => invoke<void>("characters_delete", { id });

export async function setCubismCore(source: File | string): Promise<void> {
  const dataBase64 = typeof source === "string" ? source : await fileToBase64(source);
  await invoke("characters_set_cubism_core", { dataBase64 });
  notifyCubismCoreChanged();
}

export async function removeCubismCore(): Promise<void> {
  await invoke<void>("characters_remove_cubism_core");
  notifyCubismCoreChanged();
}

const MAX_LIVE2D_EXPRESSIONS = 64;

/** Extracts all expression names from a Live2D Cubism 4 `.model3.json` object. */
export function extractLive2DExpressions(modelJson: unknown): string[] {
  if (!modelJson || typeof modelJson !== "object") return [];
  const root = modelJson as Record<string, unknown>;
  const refs = (root.FileReferences ?? root.fileReferences ?? root) as Record<string, unknown>;
  const list = refs?.Expressions ?? refs?.expressions;
  if (!Array.isArray(list)) return [];
  const out: string[] = [];
  const seen = new Set<string>();
  for (const item of list) {
    if (!item || typeof item !== "object") continue;
    const rec = item as Record<string, unknown>;
    const rawName = typeof rec.Name === "string" ? rec.Name : typeof rec.name === "string" ? rec.name : "";
    const rawFile = typeof rec.File === "string" ? rec.File : typeof rec.file === "string" ? rec.file : "";
    const fileBase = (rawFile.split("/").pop() ?? "").replace(/\.exp3\.json$/i, "");
    const name = rawName.trim() || fileBase.trim();
    if (!name) continue;
    const key = name.toLowerCase();
    if (key === "neutral" || seen.has(key)) continue;
    seen.add(key);
    out.push(name);
    if (out.length >= MAX_LIVE2D_EXPRESSIONS) break;
  }
  return out;
}

/** Reads the Live2D `.model3.json` at `avatarUrl` and returns its expression names. */
export async function loadLive2DExpressions(avatarUrl: string): Promise<string[]> {
  if (!avatarUrl || !/\.model3\.json(?:$|\?)/i.test(avatarUrl)) return [];
  try {
    const res = await fetch(avatarUrl);
    if (!res.ok) return [];
    return extractLive2DExpressions(await res.json());
  } catch {
    return [];
  }
}

export interface ExpressionEntry {
  group: string;
  index: number;
  name: string;
  fileBase: string;
  key: string;
}

/** Matches a requested expression name against all expressions in a Live2D model. */
export function matchLive2DExpression(
  exprs: ExpressionEntry[],
  rawName: string,
  fallbackRe?: RegExp | null,
): ExpressionEntry | null {
  const trimmed = rawName.trim();
  const lower = trimmed.toLowerCase();
  if (!lower || lower === "neutral") return null;

  const exact = exprs.find(
    (e) => e.name.toLowerCase() === lower || e.fileBase.toLowerCase() === lower,
  );
  if (exact) return exact;

  if (fallbackRe) {
    const hits = exprs.filter((e) => fallbackRe.test(e.key));
    if (hits.length) return hits[Math.floor(Math.random() * hits.length)] ?? null;
  }

  return (
    exprs.find(
      (e) =>
        e.name.toLowerCase().includes(lower) ||
        e.fileBase.toLowerCase().includes(lower) ||
        e.key.toLowerCase().includes(lower),
    ) ?? null
  );
}
