export type FileKind =
  | "typescript"
  | "javascript"
  | "rust"
  | "python"
  | "json"
  | "markdown"
  | "html"
  | "css"
  | "config"
  | "docker"
  | "env"
  | "git"
  | "image"
  | "shell"
  | "document";

const BY_EXTENSION: Record<string, FileKind> = {
  ts: "typescript", tsx: "typescript", mts: "typescript", cts: "typescript",
  js: "javascript", jsx: "javascript", mjs: "javascript", cjs: "javascript",
  rs: "rust",
  py: "python",
  json: "json",
  md: "markdown", mdx: "markdown",
  html: "html",
  css: "css", scss: "css",
  yml: "config", yaml: "config", toml: "config",
  png: "image", jpg: "image", jpeg: "image", svg: "image", webp: "image", gif: "image",
  sh: "shell", zsh: "shell", bash: "shell",
};

/** What a file is, judged by its name alone. */
export function fileKind(name: string): FileKind {
  const lower = name.toLowerCase();
  // Whole names first: `docker-compose.yml` is more than a YAML file.
  if (/^(dockerfile(\..+)?|docker-compose.*|\.dockerignore)$/.test(lower)) return "docker";
  if (lower.startsWith(".env")) return "env";
  if (lower.startsWith(".git")) return "git";
  const extension = /\.([^.]+)$/.exec(lower)?.[1] ?? "";
  return Object.hasOwn(BY_EXTENSION, extension) ? BY_EXTENSION[extension]! : "document";
}
