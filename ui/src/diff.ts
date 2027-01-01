export type DiffKind = "meta" | "hunk" | "add" | "remove" | "context";

export const DIFF_STYLES: Record<DiffKind, string> = {
  meta: "text-muted",
  hunk: "bg-cyan-400/10 text-cyan-300/80",
  add: "bg-shell/15 text-shell",
  remove: "bg-danger/15 text-danger",
  context: "",
};

/** Adjacent lines of one kind share a run, which keeps large diffs cheap to draw. */
export function diffRuns(text: string): { kind: DiffKind; lines: string[] }[] {
  const runs: { kind: DiffKind; lines: string[] }[] = [];
  // Only above the first hunk of a file are `---` and `+++` headers; below it they are content.
  let inHunk = false;
  for (const line of text.replace(/\n$/, "").split("\n")) {
    if (line.startsWith("diff ")) inHunk = false;
    else if (line.startsWith("@@")) inHunk = true;
    const kind: DiffKind = line.startsWith("@@")
      ? "hunk"
      : !inHunk
        ? "meta"
        : line.startsWith("+")
          ? "add"
          : line.startsWith("-")
            ? "remove"
            : "context";
    const last = runs.at(-1);
    if (last?.kind === kind) last.lines.push(line);
    else runs.push({ kind, lines: [line] });
  }
  return runs;
}

/**
 * The line numbers next to each run, old and new side by side, in the same
 * order as `runs`. Lines that belong to neither file get a blank.
 */
export function diffGutters(runs: ReturnType<typeof diffRuns>): string[] {
  let before = 0;
  let after = 0;
  let highest = 0;
  const rows = runs.map((run) =>
    run.lines.map((line): [string, string] => {
      highest = Math.max(highest, before, after);
      if (run.kind === "hunk") {
        const start = /^@@ -(\d+)(?:,\d+)? \+(\d+)/.exec(line);
        before = Number(start?.[1] ?? 0);
        after = Number(start?.[2] ?? 0);
        return ["", ""];
      }
      // Merges have hunks of another form, whose lines stay without numbers.
      if (before === 0 && after === 0) return ["", ""];
      if (run.kind === "add") return ["", String(after++)];
      if (run.kind === "remove") return [String(before++), ""];
      // Not a line of the file: "\ No newline at end of file" or a note about the length.
      if (run.kind === "meta" || (line !== "" && !line.startsWith(" "))) return ["", ""];
      return [String(before++), String(after++)];
    }),
  );
  const width = String(Math.max(highest, before, after)).length;
  return rows.map((run) => run.map(([a, b]) => `${a.padStart(width)} ${b.padStart(width)}`).join("\n"));
}
