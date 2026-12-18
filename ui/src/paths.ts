/** Paths of any server, so nothing here may assume the separator of this machine. */

const separator = (path: string) => (path.includes("\\") && !path.includes("/") ? "\\" : "/");

/** Without the separators at the end, except where they are the whole path. */
export const trimPath = (path: string) => path.trim().replace(/(?<=[^/\\:])[/\\]+$/, "");

export const baseName = (path: string) => trimPath(path).split(/[/\\]/).pop() ?? "";

export function joinPath(parent: string, name: string): string {
  return /[/\\]$/.test(parent) ? parent + name : parent + separator(parent) + name;
}

/** Every folder on the way to `path`, outermost first. */
export function crumbsOf(path: string): { name: string; path: string }[] {
  const root = /^([A-Za-z]:)?[/\\]/.exec(path)?.[0] ?? "";
  const crumbs = root ? [{ name: root, path: root }] : [];
  let at = root;
  for (const name of path.slice(root.length).split(/[/\\]/).filter(Boolean)) {
    at = at ? joinPath(at, name) : name;
    crumbs.push({ name, path: at });
  }
  return crumbs;
}

/** Why `name` cannot be a new folder; empty when it can. */
export function nameProblem(name: string): string {
  if (/[/\\]/.test(name)) return "이름에는 / 와 \\ 를 쓸 수 없습니다.";
  if (name === "." || name === "..") return "사용할 수 없는 이름입니다.";
  return "";
}
