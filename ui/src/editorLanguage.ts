import { StreamLanguage, type StreamParser } from "@codemirror/language";
import type { Extension } from "@codemirror/state";

const legacy = async <M>(load: Promise<M>, pick: (mode: M) => StreamParser<unknown>): Promise<Extension> =>
  StreamLanguage.define(pick(await load));

const javascript = async (jsx: boolean, typescript: boolean) =>
  (await import("@codemirror/lang-javascript")).javascript({ jsx, typescript });

/** Every language is imported only here, so each becomes a chunk of its own. */
const LOADERS = {
  javascript: () => javascript(false, false),
  jsx: () => javascript(true, false),
  typescript: () => javascript(false, true),
  tsx: () => javascript(true, true),
  rust: async () => (await import("@codemirror/lang-rust")).rust(),
  python: async () => (await import("@codemirror/lang-python")).python(),
  json: async () => (await import("@codemirror/lang-json")).json(),
  html: async () => (await import("@codemirror/lang-html")).html(),
  css: async () => (await import("@codemirror/lang-css")).css(),
  markdown: async () => (await import("@codemirror/lang-markdown")).markdown(),
  yaml: async () => (await import("@codemirror/lang-yaml")).yaml(),
  xml: async () => (await import("@codemirror/lang-xml")).xml(),
  sql: async () => (await import("@codemirror/lang-sql")).sql(),
  cpp: async () => (await import("@codemirror/lang-cpp")).cpp(),
  go: async () => (await import("@codemirror/lang-go")).go(),
  java: async () => (await import("@codemirror/lang-java")).java(),
  shell: () => legacy(import("@codemirror/legacy-modes/mode/shell"), (m) => m.shell),
  toml: () => legacy(import("@codemirror/legacy-modes/mode/toml"), (m) => m.toml),
  dockerfile: () => legacy(import("@codemirror/legacy-modes/mode/dockerfile"), (m) => m.dockerFile),
  properties: () => legacy(import("@codemirror/legacy-modes/mode/properties"), (m) => m.properties),
  powershell: () => legacy(import("@codemirror/legacy-modes/mode/powershell"), (m) => m.powerShell),
} satisfies Record<string, () => Promise<Extension>>;

type LanguageId = keyof typeof LOADERS;

const EXTENSIONS: Partial<Record<LanguageId, string>> = {
  javascript: "js mjs cjs",
  jsx: "jsx",
  typescript: "ts mts cts",
  tsx: "tsx",
  rust: "rs",
  python: "py pyw",
  json: "json jsonc",
  html: "html htm vue svelte svg",
  css: "css scss less",
  markdown: "md mdx markdown",
  yaml: "yml yaml",
  xml: "xml plist xaml",
  sql: "sql",
  cpp: "c h cpp cc cxx hpp hh hxx",
  go: "go",
  java: "java kt kts",
  shell: "sh bash zsh",
  toml: "toml",
  dockerfile: "dockerfile",
  properties: "properties ini env",
  powershell: "ps1 psm1 psd1",
};

const byExtension = new Map(
  Object.entries(EXTENSIONS).flatMap(([id, list]) => list.split(" ").map((ext) => [ext, id as LanguageId] as const)),
);

/** Files known by their whole name, in lower case. */
const FILENAMES = new Map<string, LanguageId>([
  ["dockerfile", "dockerfile"],
  ["containerfile", "dockerfile"],
  // There is no Makefile mode. Its recipes are shell.
  ["makefile", "shell"],
  ["gnumakefile", "shell"],
  [".bashrc", "shell"],
  [".bash_profile", "shell"],
  [".bash_aliases", "shell"],
  [".profile", "shell"],
  [".zshrc", "shell"],
  [".zshenv", "shell"],
  [".zprofile", "shell"],
  ["cargo.lock", "toml"],
  [".editorconfig", "properties"],
  [".gitconfig", "properties"],
  [".npmrc", "properties"],
]);

export function languageIdForPath(path: string): LanguageId | null {
  const name = path.slice(Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\")) + 1).toLowerCase();
  const known = FILENAMES.get(name);
  if (known) return known;
  if (name === ".env" || name.startsWith(".env.")) return "properties";
  if (name.startsWith("dockerfile.")) return "dockerfile";
  const dot = name.lastIndexOf(".");
  return (dot < 0 ? undefined : byExtension.get(name.slice(dot + 1))) ?? null;
}

export async function loadLanguageExtension(path: string): Promise<Extension | null> {
  const id = languageIdForPath(path);
  return id ? LOADERS[id]() : null;
}
