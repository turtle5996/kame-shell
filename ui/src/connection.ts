import type { Node } from "./types";

/**
 * `local`: this machine's server, which is also what a browser and `KAME_SERVER` use.
 * `remote_hub`: the Main Host on another machine.
 * `standalone_fallback`: this machine's server while that Main Host is away.
 */
export type ConnectionMode = "local" | "remote_hub" | "standalone_fallback";

/** As the desktop shell reports it. `url` and `token` are the ones in use. */
export interface ConnectionInfo {
  url: string;
  token: string;
  local_url: string;
  local_token: string;
  remote_url: string | null;
  remote_token: string | null;
  hub_name: string | null;
  mode: ConnectionMode;
  /** This computer, by the id its own server gave it. Null when that cannot be told. */
  local_node_id?: string | null;
  local_node_name?: string | null;
  /** Where other servers reach this computer. */
  local_address?: string | null;
}

export const localConnection = (url: string, token: string): ConnectionInfo => ({
  url,
  token,
  local_url: url,
  local_token: token,
  remote_url: null,
  remote_token: null,
  hub_name: null,
  mode: "local",
});

/** Keeps the address of the Main Host, for the way back. */
export const toLocalFallback = (info: ConnectionInfo): ConnectionInfo => ({
  ...info,
  url: info.local_url,
  token: info.local_token,
  mode: "standalone_fallback",
});

export const toRemoteHub = (
  info: ConnectionInfo,
  url: string,
  token: string,
  hubName: string,
): ConnectionInfo => ({
  ...info,
  url,
  token,
  remote_url: url,
  remote_token: token,
  hub_name: hubName,
  mode: "remote_hub",
});

export const sameTarget = (a: ConnectionInfo, b: ConnectionInfo) => a.url === b.url && a.token === b.token;

const PROBE_MS = 4_000;

async function get(url: string, token?: string): Promise<Response> {
  const abort = new AbortController();
  const timer = setTimeout(() => abort.abort(), PROBE_MS);
  try {
    return await fetch(url, {
      signal: abort.signal,
      headers: token === undefined ? undefined : { Authorization: `Bearer ${token}` },
    });
  } finally {
    clearTimeout(timer);
  }
}

/** Whether a server answers there and, if a token is given, takes it. Never fails. */
export async function isReachable(url: string, token?: string): Promise<boolean> {
  try {
    if (!(await get(`${url}/api/v1/health`)).ok) return false;
    return token === undefined || (await get(`${url}/api/v1/node`, token)).ok;
  } catch {
    return false;
  }
}

/** Calls back when the network or the user returns, as after sleep. Returns how to stop. */
export function onWake(callback: () => void): () => void {
  if (typeof window === "undefined" || typeof document === "undefined") return () => undefined;
  const onVisible = () => {
    if (document.visibilityState === "visible") callback();
  };
  window.addEventListener("online", callback);
  document.addEventListener("visibilitychange", onVisible);
  return () => {
    window.removeEventListener("online", callback);
    document.removeEventListener("visibilitychange", onVisible);
  };
}

/** Which server runs live calls; `auto` is the hub, or this machine while that is away. */
export type LiveCallServer = "auto" | "hub" | "local";

/** The connection for a live call, which may be to another server than the one in use. */
export async function liveCallConnection(info: ConnectionInfo, choice: LiveCallServer): Promise<ConnectionInfo> {
  const local = toLocalFallback(info);
  if (choice === "local") return local;
  if (choice === "hub") {
    const { remote_url, remote_token, hub_name } = info;
    return remote_url ? toRemoteHub(info, remote_url, remote_token ?? "", hub_name ?? "") : info;
  }
  return sameTarget(info, local) || (await isReachable(info.url, info.token)) ? info : local;
}

interface Watch {
  probe: () => Promise<boolean>;
  /** Gives false when there is nothing to fall back to; the watch then goes on. */
  onLost: () => Promise<boolean>;
  interval?: number;
  /** How many probes in a row have to fail. */
  limit?: number;
}

/** By default a server counts as lost after about 15 seconds. Returns how to stop. */
export function watchHub({ probe, onLost, interval = 3_000, limit = 5 }: Watch): () => void {
  let stopped = false;
  let failures = 0;
  let timer: ReturnType<typeof setTimeout>;
  const check = async () => {
    const started = Date.now();
    failures = (await probe()) ? 0 : failures + 1;
    if (stopped) return;
    if (failures >= limit && (await onLost())) return;
    if (!stopped) timer = setTimeout(check, Math.max(0, interval - (Date.now() - started)));
  };
  timer = setTimeout(check, interval);
  return () => {
    stopped = true;
    clearTimeout(timer);
  };
}

/**
 * The same machine in the list of another server. Each server gives out its own
 * ids, so an id alone may belong to another machine.
 */
export function findSameNode(node: Node, nodes: Node[]): Node | undefined {
  return (
    nodes.find((n) => n.id === node.id && n.name === node.name) ??
    nodes.find((n) => Boolean(n.address) && n.address === node.address)
  );
}

const plainAddress = (address: string) =>
  address
    .trim()
    .replace(/^http:\/\//, "")
    .replace(/\/+$/, "")
    .toLowerCase();

/**
 * The id of this computer on the server in use, whose list is `nodes`. Null when
 * it is not known there, or not for sure: the ids of another server are its own.
 */
export function findLocalNodeId(info: ConnectionInfo | undefined, nodes: Node[]): string | null {
  if (!info?.local_node_id) return null;
  if (info.url === info.local_url) return info.local_node_id;
  const { local_address: address, local_node_name: name } = info;
  const reached = address && nodes.find((n) => n.address && plainAddress(n.address) === plainAddress(address));
  if (reached) return reached.id;
  const named = name ? nodes.filter((n) => n.name.toLowerCase() === name.toLowerCase()) : [];
  return named.length === 1 ? (named[0]?.id ?? null) : null;
}
