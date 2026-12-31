import { useCallback, useEffect, useId, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { api, type Effort, type ModelChange } from "../api";
import type { AiProfile } from "../types";
import { baseModel, modelEntries, modelLabel, type ModelEntry } from "../modelList";
import { Badge } from "./Badge";

interface Family {
  name: string;
  /** Shortcuts only; any other model can be typed in. */
  models: string[];
  icon: ReactNode;
}

const CLAUDE: Family = {
  name: "Claude",
  models: ["claude-opus-5-6", "claude-sonnet-5-6", "claude-fable-5-2", "claude-haiku-5-5"],
  icon: <path d="M8 1.5v13M1.5 8h13M3.4 3.4l9.2 9.2M12.6 3.4l-9.2 9.2" />,
};
const CODEX: Family = {
  name: "Codex",
  models: ["gpt-5.4", "gpt-5.4-mini", "o3"],
  icon: <path d="M8 1.5l5.6 3.25v6.5L8 14.5l-5.6-3.25v-6.5zM5.5 6l2 2-2 2M8.5 10h2" />,
};
const GEMINI: Family = {
  name: "Gemini",
  models: ["gemini-2.5-pro", "gemini-2.5-flash"],
  icon: (
    <path
      fill="currentColor"
      d="M8 1.5c.6 3.9 2.6 5.9 6.5 6.5-3.9.6-5.9 2.6-6.5 6.5C7.4 10.6 5.4 8.6 1.5 8 5.4 7.4 7.4 5.4 8 1.5z"
    />
  ),
};
const ANTIGRAVITY: Family = {
  name: "Antigravity",
  models: ["gemini-4-neon", "gemini-4-carbon", "gemini-4-hydrogen"],
  icon: <path d="M2 14C5 14 5.5 2 8 2s3 12 6 12M5.5 9.5h5" />,
};
const LOCAL: Family = {
  name: "Local LLM",
  models: [],
  icon: <path d="M4 4h8v8H4zM6.5 1.5V4M9.5 1.5V4M6.5 12v2.5M9.5 12v2.5M1.5 6.5H4M1.5 9.5H4M12 6.5h2.5M12 9.5h2.5" />,
};
const OTHER: Family = {
  name: "기타 AI",
  models: [],
  icon: <path d="M3 4l4 4-4 4M8.5 12H13" />,
};

const FAMILIES: Record<string, Family> = {
  "agy-cli": ANTIGRAVITY,
  anthropic: CLAUDE,
  "claude-cli": CLAUDE,
  openai: CODEX,
  "codex-cli": { ...CODEX, models: ["gpt-6.3-astra", "gpt-6.2-astra", "gpt-6.2-sol", "gpt-6.1-terra", "gpt-6.1-sol", "gpt-6-astra", "gpt-6-sol", "gpt-6-luna", "gpt-5.6-luna"] },
  google: GEMINI,
  "gemini-cli": GEMINI,
  ollama: LOCAL,
  llamacpp: LOCAL,
  vllm: LOCAL,
  mlx: LOCAL,
};
const familyOf = (profile: AiProfile) => FAMILIES[profile.provider] ?? OTHER;

const EFFORTS: { value: Effort; label: string }[] = [
  { value: "low", label: "낮음" },
  { value: "medium", label: "중간" },
  { value: "high", label: "높음" },
  { value: "max", label: "최대" },
];

/** Live lists by server and provider, shown right away while a newer one is on its way. */
const liveModels = new Map<string, string[]>();

interface Props {
  profile: AiProfile;
  /** Server the AI runs on. Only presets are offered while it is unknown. */
  nodeId?: string;
  /** Session override, if any. */
  model: string | null;
  /** Null while the AI uses its own default. */
  effort: string | null;
  onSwitch: (change: ModelChange) => void;
  /** Prefers opening above the button, for use near the bottom of the window. */
  up?: boolean;
}

export function ModelSwitcher(props: Props) {
  const { profile, model, effort, up = false } = props;
  const [place, setPlace] = useState<{ up: boolean; height: number } | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const open = place !== null;
  const close = () => setPlace(null);

  useEffect(() => {
    if (!open) return;
    const onPointer = (e: PointerEvent) => {
      if (!root.current?.contains(e.target as globalThis.Node)) close();
    };
    // Capture phase, so Escape closes the menu before it can leave the workspace.
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      close();
      trigger.current?.focus();
    };
    document.addEventListener("pointerdown", onPointer);
    document.addEventListener("keydown", onKey, true);
    window.addEventListener("resize", close);
    return () => {
      document.removeEventListener("pointerdown", onPointer);
      document.removeEventListener("keydown", onKey, true);
      window.removeEventListener("resize", close);
    };
  }, [open]);

  const toggle = () => {
    if (open || !trigger.current) return close();
    // Whichever side has room; the margin leaves out the window's own bars.
    const { top, bottom } = trigger.current.getBoundingClientRect();
    const above = top - 48;
    const below = window.innerHeight - bottom - 48;
    const wanted = 420;
    const flip = (up ? above : below) < wanted && (up ? below > above : above > below);
    const goesUp = up !== flip;
    setPlace({ up: goesUp, height: Math.min(wanted, goesUp ? above : below) });
  };

  const name = model ? modelLabel(baseModel(profile.provider, model)).label : profile.name;
  const level = EFFORTS.find((e) => e.value === effort)?.label ?? effort;

  return (
    <div ref={root} className="relative">
      <button
        ref={trigger}
        type="button"
        aria-haspopup="dialog"
        aria-expanded={open}
        onClick={toggle}
        title={`${profile.name} · ${model || profile.model || "기본 모델"}${level ? ` · 추론 강도 ${level}` : ""}`}
        className={`flex max-w-72 items-center gap-1.5 rounded-md border border-line px-2 py-1 hover:bg-raised ${
          open ? "bg-raised" : ""
        }`}
      >
        <FamilyIcon profile={profile} size={14} />
        <span className="min-w-0 truncate">{name}</span>
        {level && <span className="shrink-0 text-muted">· {level}</span>}
        <span aria-hidden className="shrink-0 text-muted">
          ▾
        </span>
      </button>
      {place && (
        <Picker
          {...props}
          className={place.up ? "bottom-full mb-1" : "top-full mt-1"}
          style={{ height: place.height }}
          onDone={() => {
            close();
            trigger.current?.focus();
          }}
        />
      )}
    </div>
  );
}

interface PickerProps extends Props {
  className: string;
  style: CSSProperties;
  onDone: () => void;
}

function Picker({ profile, nodeId, model, effort, onSwitch, className, style, onDone }: PickerProps) {
  const { provider } = profile;
  const key = `${nodeId}/${provider}`;
  const [query, setQuery] = useState("");
  const [custom, setCustom] = useState("");
  const [loading, setLoading] = useState(false);
  const [failed, setFailed] = useState(false);
  const latest = useRef(0);

  const load = useCallback(async () => {
    if (!nodeId) return;
    const request = ++latest.current;
    setLoading(true);
    setFailed(false);
    let ok = true;
    try {
      const { models } = await api.listProviderModels(nodeId, provider);
      if (models.length > 0) liveModels.set(key, models);
      else liveModels.delete(key);
    } catch {
      // An older or unreachable server: what is known already stays usable.
      ok = false;
    }
    if (request !== latest.current) return;
    setLoading(false);
    setFailed(!ok);
  }, [nodeId, provider, key]);
  useEffect(() => {
    void load();
    return () => void latest.current++;
  }, [load]);

  const known = liveModels.get(key) ?? familyOf(profile).models;
  const current = model ? baseModel(provider, model) : "";
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const matches = modelEntries(provider, [...(current ? [current] : []), ...known]).filter((e) => {
    const text = `${e.id} ${e.label}`.toLowerCase();
    return words.every((word) => text.includes(word));
  });
  const fallback = profile.model ? modelLabel(baseModel(provider, profile.model)).label : "";
  const showDefault = words.every((word) => `기본 모델 ${fallback}`.toLowerCase().includes(word));
  const newer = matches.filter((e) => !e.older);
  const older = matches.filter((e) => e.older);

  const choose = (next: string) => {
    onDone();
    onSwitch({ ai_profile_id: profile.id, model: next, ...(effort && { effort }) });
  };

  return (
    <div
      role="dialog"
      aria-label={`${profile.name} 모델 선택`}
      style={style}
      className={`absolute right-0 z-30 flex w-72 max-w-[calc(100vw-2rem)] flex-col overflow-hidden rounded-xl border border-line bg-raised shadow-xl shadow-black/50 ${className}`}
    >
      <div className="flex shrink-0 items-center gap-2 py-1.5 pr-1.5 pl-3">
        <span aria-hidden className="size-2 shrink-0 rounded-full" style={{ background: profile.color }} />
        <span className="min-w-0 truncate font-semibold">{profile.name}</span>
        <Badge backend={profile.backend_type} color={profile.color} />
        <button
          type="button"
          onClick={() => void load()}
          disabled={loading || !nodeId}
          aria-label="모델 목록 새로고침"
          title="모델 목록 새로고침"
          className="ml-auto grid size-7 shrink-0 place-items-center rounded-md text-muted hover:bg-line hover:text-text disabled:opacity-60"
        >
          <span aria-hidden className={loading ? "animate-spin" : ""}>
            ↻
          </span>
        </button>
      </div>
      <div className="flex shrink-0 items-center gap-1 border-y border-line px-1.5 py-1">
        <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden className="ml-1.5 shrink-0 text-muted">
          <path d="M11 11l3.5 3.5M12.5 7a5.5 5.5 0 11-11 0 5.5 5.5 0 0111 0z" {...STROKE} />
        </svg>
        <input
          autoFocus
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="모델 검색..."
          aria-label="모델 검색"
          {...PLAIN_TEXT}
          className="min-w-0 flex-1 rounded bg-transparent px-1.5 py-1 placeholder:text-muted"
        />
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto p-1.5">
        {failed && (
          <p role="status" className="px-2 py-1 text-xs text-muted">
            최신 목록을 가져오지 못해 저장된 목록을 표시합니다.
          </p>
        )}
        {showDefault && (
          <ModelRow
            entry={{ id: "", label: "기본 모델", hint: fallback, older: false }}
            selected={current === ""}
            onChoose={choose}
          />
        )}
        {newer.map((e) => (
          <ModelRow key={e.id} entry={e} selected={e.id === current} onChoose={choose} />
        ))}
        {older.length > 0 && (
          <details open={words.length > 0 || older.some((e) => e.id === current)} className="mt-1">
            <summary className="cursor-pointer px-2 py-1 text-xs text-muted hover:text-text">
              이전 모델 {older.length}개
            </summary>
            {older.map((e) => (
              <ModelRow key={e.id} entry={e} selected={e.id === current} onChoose={choose} />
            ))}
          </details>
        )}
        {matches.length === 0 && !showDefault && <p className="px-2 py-3 text-muted">일치하는 모델이 없습니다.</p>}
        <form
          className="p-1"
          onSubmit={(e) => {
            e.preventDefault();
            if (custom.trim()) choose(custom.trim());
          }}
        >
          <input
            value={custom}
            onChange={(e) => setCustom(e.target.value)}
            placeholder="다른 모델 이름 입력 후 Enter"
            aria-label="다른 모델 이름 입력"
            {...PLAIN_TEXT}
            className="w-full rounded border border-line bg-ink px-2 py-1 placeholder:text-muted"
          />
        </form>
      </div>

      <EffortBar
        effort={effort}
        onChange={(next) => onSwitch({ ai_profile_id: profile.id, model: model ?? "", effort: next })}
      />
    </div>
  );
}

function ModelRow({
  entry,
  selected,
  onChoose,
}: {
  entry: ModelEntry;
  selected: boolean;
  onChoose: (model: string) => void;
}) {
  return (
    <button
      type="button"
      aria-pressed={selected}
      onClick={() => onChoose(entry.id)}
      title={entry.id || undefined}
      className={`flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left hover:bg-line ${
        selected ? "bg-line/60" : ""
      }`}
    >
      <span className="min-w-0 truncate">
        {entry.label}
        {entry.hint && <span className="ml-1.5 text-xs text-muted">{entry.hint}</span>}
      </span>
      {selected && (
        <span aria-hidden className="ml-auto shrink-0 font-semibold text-shell">
          ✓
        </span>
      )}
    </button>
  );
}

/** Radio buttons drawn as a stepped slider, so that "not chosen" can be shown too. */
function EffortBar({ effort, onChange }: { effort: string | null; onChange: (effort: Effort) => void }) {
  const name = useId();
  const at = EFFORTS.findIndex((e) => e.value === effort);
  return (
    <fieldset className="shrink-0 border-t border-line px-3 py-2">
      <legend className="sr-only">추론 강도</legend>
      <p className="mb-1 flex justify-between text-xs text-muted">
        추론 강도 <strong className="font-semibold text-text">{EFFORTS[at]?.label ?? "기본"}</strong>
      </p>
      <div className="relative flex justify-between">
        <span className="absolute inset-x-5 top-3 h-0.5 -translate-y-1/2 rounded bg-line" />
        <span
          className="absolute top-3 left-5 h-0.5 -translate-y-1/2 rounded bg-shell transition-[width]"
          style={{ width: `calc((100% - 2.5rem) * ${Math.max(0, at) / (EFFORTS.length - 1)})` }}
        />
        {EFFORTS.map(({ value, label }, i) => (
          <label
            key={value}
            className="relative flex w-10 cursor-pointer flex-col items-center rounded-md has-focus-visible:outline-2 has-focus-visible:outline-shell"
          >
            <input
              type="radio"
              name={name}
              value={value}
              checked={i === at}
              onChange={() => onChange(value)}
              className="sr-only"
            />
            <span aria-hidden className="grid size-6 place-items-center">
              <span
                className={`rounded-full border-2 transition-all ${
                  i === at
                    ? "size-4 border-shell bg-text"
                    : i < at
                      ? "size-2.5 border-shell bg-shell"
                      : "size-2.5 border-muted bg-raised"
                }`}
              />
            </span>
            <span className={`text-[11px] leading-4 ${i === at ? "text-text" : "text-muted"}`}>{label}</span>
          </label>
        ))}
      </div>
    </fieldset>
  );
}

const PLAIN_TEXT = { spellCheck: false, autoCapitalize: "off", autoCorrect: "off" } as const;
const STROKE = {
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.5,
  strokeLinecap: "round",
  strokeLinejoin: "round",
} as const;

function FamilyIcon({ profile, size }: { profile: AiProfile; size: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      aria-hidden
      className="shrink-0"
      style={{ color: profile.color }}
      {...STROKE}
    >
      {familyOf(profile).icon}
    </svg>
  );
}
