/** How the model picker shows what a provider lists. */
export interface ModelEntry {
  id: string;
  label: string;
  hint?: string;
  /** A previous generation, shown folded away. */
  older: boolean;
}

/** Antigravity lists each model once per effort, which the effort bar already picks. */
const EFFORT_SUFFIX = /-(none|low|medium|high|xhigh|max)$/;
/** Shortcuts of Claude CLI for the latest models, listed under their full names too. */
const ALIASES = new Set(["opus", "sonnet", "haiku", "default"]);
const CLAUDE = /^claude-(opus|sonnet|haiku|fable)-(\d+)(?:-(\d+))?(?:-\d{8})?$/;
const HINTS: Record<string, string> = {
  opus: "가장 똑똑함, 복잡한 작업용",
  sonnet: "균형, 일반 작업용",
  haiku: "가장 빠르고 저렴함",
  fable: "가장 어려운 작업용",
};

export const baseModel = (provider: string, model: string) =>
  provider === "agy-cli" ? model.replace(EFFORT_SUFFIX, "") : model;

export function modelLabel(model: string): { label: string; hint?: string } {
  const codex = /^gpt-(\d+(?:\.\d+)?)-(astra|sol|terra|luna)$/.exec(model);
  if (codex?.[2]) {
    const [, version, name] = codex;
    return { label: `${name.charAt(0).toUpperCase()}${name.slice(1)} ${version}` };
  }
  const v = parse(model);
  if (!v) return { label: model };
  const { tier, major, minor } = v;
  const ver = minor ? `${major}.${minor}` : major;
  return { label: `${tier.charAt(0).toUpperCase()}${tier.slice(1)} ${ver}`, hint: HINTS[tier] };
}

function parse(model: string) {
  const [, tier, major, minor] = CLAUDE.exec(model) ?? [];
  return tier && major ? { tier, major, minor } : null;
}

const version = (model: string) => {
  const v = parse(model);
  return v ? { tier: v.tier, at: Number(v.major) * 1000 + Number(v.minor ?? "0") } : null;
};

export function modelEntries(provider: string, models: string[]): ModelEntry[] {
  const claude = provider === "claude-cli" || provider === "anthropic";
  const ids = [...new Set(models.map((m) => baseModel(provider, m)))].filter(
    (m) => !(claude && ALIASES.has(m)),
  );
  const newest = new Map<string, number>();
  for (const id of ids) {
    const v = version(id);
    if (v) newest.set(v.tier, Math.max(newest.get(v.tier) ?? 0, v.at));
  }
  const entries = ids.map((id) => {
    const v = version(id);
    return { id, ...modelLabel(id), older: !!v && v.at < (newest.get(v.tier) ?? 0) };
  });
  return [...entries.filter((e) => !e.older), ...entries.filter((e) => e.older)];
}
