import type { ReactNode } from "react";

export type ProviderKind = "claude" | "antigravity" | "codex" | "opencode" | "local" | "unknown";

/** What is known of an AI; any of it may be missing. */
export interface ProviderHints {
  provider?: string | null;
  /** Id of its profile, such as "codex" or "my-server:codex". */
  id?: string | null;
  /** Name of its profile. */
  name?: string | null;
}

const MATCHES: [ProviderKind, RegExp][] = [
  ["claude", /claude|anthropic/],
  ["antigravity", /antigravity|(^|[^a-z])agy/],
  ["opencode", /opencode/],
  ["codex", /codex|openai/],
  ["local", /ollama|local|llama\.?cpp|vllm|mlx/],
];

const kindOf = (text: string): ProviderKind =>
  MATCHES.find(([, pattern]) => pattern.test(text.toLowerCase()))?.[0] ?? "unknown";

/** The provider decides when it is known; otherwise the id of the profile does, then its name. */
export function resolveProvider({ provider, id, name }: ProviderHints): ProviderKind {
  if (provider) return kindOf(provider);
  // Profiles of other servers start with the id of that server, which tells nothing about the AI.
  const byId = kindOf(id?.split(":").at(-1) ?? "");
  return byId === "unknown" ? kindOf(name ?? "") : byId;
}

/** Drawn on a 16×16 grid in the color of the text. */
const LOGOS: Record<ProviderKind, { color: string; art: ReactNode }> = {
  claude: {
    color: "#f59e0b",
    art: <path strokeWidth="1.8" d="M8 1.5v13M1.5 8h13M3.4 3.4l9.2 9.2M12.6 3.4l-9.2 9.2" />,
  },
  antigravity: {
    color: "#60a5fa",
    art: (
      <path
        fill="currentColor"
        strokeWidth="1"
        d="M1.8 13.6C4.8 12.6 5.6 2.2 8 2.2s3.2 10.4 6.2 11.4c-2.6.5-3.6-3.4-6.2-3.4s-3.6 3.9-6.2 3.4z"
      />
    ),
  },
  codex: {
    color: "#10b981",
    art: [0, 60, 120].map((angle) => (
      <rect
        key={angle}
        x="5.2"
        y="1.4"
        width="5.6"
        height="13.2"
        rx="2.8"
        strokeWidth="1.2"
        transform={`rotate(${angle} 8 8)`}
      />
    )),
  },
  opencode: {
    color: "#f472b6",
    art: (
      <>
        <rect x="1.75" y="1.75" width="12.5" height="12.5" rx="1.5" />
        <path d="M6.4 5.8L4.2 8l2.2 2.2M9.6 5.8L11.8 8l-2.2 2.2" />
      </>
    ),
  },
  local: {
    color: "#a855f7",
    art: <path d="M8 1.5l5.6 3.25v6.5L8 14.5l-5.6-3.25v-6.5zM2.4 4.75L8 8l5.6-3.25M8 8v6.5" />,
  },
  unknown: {
    color: "var(--color-muted)",
    art: (
      <>
        <circle cx="8" cy="8" r="6.25" strokeWidth="1.2" />
        <path
          fill="currentColor"
          stroke="none"
          d="M8 4.6c.4 2.2 1.2 3 3.4 3.4-2.2.4-3 1.2-3.4 3.4-.4-2.2-1.2-3-3.4-3.4 2.2-.4 3-1.2 3.4-3.4z"
        />
      </>
    ),
  },
};

interface Props extends ProviderHints {
  size?: number;
  className?: string;
}

/** The mark of an AI. Only decoration: its name has to be told next to it. */
export function ProviderLogo({ size = 16, className = "", ...hints }: Props) {
  const kind = resolveProvider(hints);
  const { color, art } = LOGOS[kind];
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.4"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      data-provider={kind}
      className={`shrink-0 ${className}`}
      style={{ color }}
    >
      {art}
    </svg>
  );
}
