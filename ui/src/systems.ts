import type { AiProfile, Node } from "./types";

/** One server and the AIs on it: the main AI at the centre, the others orbiting it. */
export interface System {
  node: Node;
  /** The main AI. Null when no AI lives on this server. */
  sun: AiProfile | null;
  /** Every other AI. */
  planets: AiProfile[];
}

/** Synced back and forth, old copies of an AI carry two servers in their id: `nas:mac:claude`. */
const isGhost = ({ id }: AiProfile) => id.split(":").length >= 3;

/** Standalone Gemini is no longer offered: Antigravity covers it. Old profiles may remain. */
export const isOffered = (profile: AiProfile) =>
  profile.provider !== "google" && profile.provider !== "gemini-cli" && !isGhost(profile);

/** As if the server `id`, when it is known, were the Main Host. */
export const withMainHost = (nodes: Node[], id: string | undefined): Node[] =>
  nodes.some((n) => n.id === id) ? nodes.map((n) => ({ ...n, is_main_host: n.id === id })) : nodes;

/**
 * Groups the AIs by the server they run on. The Main Host always comes first;
 * which server that is never changes where an AI belongs.
 */
export function toSystems(nodes: Node[], profiles: AiProfile[]): System[] {
  const main = nodes.find((n) => n.is_main_host) ?? nodes[0];
  if (!main) return [];
  const ordered = [main, ...nodes.filter((n) => n !== main)];
  return ordered.map((node) => {
    const own = profiles.filter((p) => p.default_node_id === node.id && isOffered(p));
    const sun = own.find((p) => p.id === node.primary_ai_profile_id) ?? own[0] ?? null;
    return { node, sun, planets: own.filter((p) => p !== sun) };
  });
}

export const hasAi = ({ sun, planets }: System, profileId: string) =>
  sun?.id === profileId || planets.some((p) => p.id === profileId);
