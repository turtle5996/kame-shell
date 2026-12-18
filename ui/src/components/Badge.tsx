import type { BackendType } from "../types";

export function Badge({ backend, color }: { backend: BackendType; color: string }) {
  return (
    <span
      className="rounded-sm border px-1 font-mono text-[10px] leading-4 font-semibold"
      style={{ color, borderColor: `color-mix(in srgb, ${color} 45%, transparent)` }}
    >
      {backend.toUpperCase()}
    </span>
  );
}

/** What an AI is for. Nothing when no role has been given to it. */
export function RoleBadge({ role, color }: { role?: string | null; color: string }) {
  if (!role) return null;
  return (
    <span
      title={role}
      className="max-w-40 min-w-12 truncate rounded-full px-2 text-[11px] leading-5"
      style={{ background: `color-mix(in srgb, ${color} 18%, transparent)` }}
    >
      {role}
    </span>
  );
}
