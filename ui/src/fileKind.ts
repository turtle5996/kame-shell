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
  | "video"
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
  bmp: "image", ico: "image", avif: "image",
  mp4: "video", m4v: "video", webm: "video", mov: "video", ogv: "video", mkv: "video", avi: "video",
  sh: "shell", zsh: "shell", bash: "shell",
};

const BINARY_IMAGE_MIME: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  webp: "image/webp",
  gif: "image/gif",
  bmp: "image/bmp",
  ico: "image/x-icon",
  avif: "image/avif",
};

const VIDEO_MIME: Record<string, string> = {
  mp4: "video/mp4",
  m4v: "video/mp4",
  webm: "video/webm",
  mov: "video/quicktime",
  ogv: "video/ogg",
  mkv: "video/x-matroska",
  avi: "video/x-msvideo",
};

export type MediaPreviewKind = "image" | "video";

/** MIME type and viewer kind for binary media files shown in a previewer instead of the text editor. */
export function mediaPreview(name: string): { kind: MediaPreviewKind; mime: string } | null {
  const extension = /\.([^.]+)$/.exec(name.toLowerCase())?.[1] ?? "";
  if (Object.hasOwn(BINARY_IMAGE_MIME, extension)) {
    return { kind: "image", mime: BINARY_IMAGE_MIME[extension]! };
  }
  if (Object.hasOwn(VIDEO_MIME, extension)) {
    return { kind: "video", mime: VIDEO_MIME[extension]! };
  }
  return null;
}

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
