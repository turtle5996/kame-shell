import { useSyncExternalStore } from "react";
import { api, onConnectionChange } from "./api";
import { shownQuotas } from "./quota";
import type { NodeQuotasResponse } from "./types";

export interface QuotaState {
  data?: NodeQuotasResponse;
  error?: string;
  loading: boolean;
}

interface Entry {
  state: QuotaState;
  /** When the last request started; only its answer counts. */
  startedAt: number;
  request: number;
}

const IDLE: QuotaState = { loading: false };
/** By server, so the status bar, its popover and the settings always agree. */
const entries = new Map<string, Entry>();
const listeners = new Set<() => void>();

const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => void listeners.delete(listener);
};

function update(entry: Entry, state: QuotaState) {
  entry.state = state;
  listeners.forEach((listener) => listener());
}

// Another server has its own list of servers.
onConnectionChange((switched) => {
  if (!switched) return;
  entries.clear();
  listeners.forEach((listener) => listener());
});

/** Asks the server unless it was asked within `maxAge` milliseconds. */
export function loadQuotas(nodeId: string, maxAge: number) {
  const entry = entries.get(nodeId);
  if (entry && (entry.state.loading || Date.now() - entry.startedAt < maxAge)) return;
  void request(nodeId, false);
}

/** Makes the server ask the providers again instead of answering from its cache. */
export const refreshQuotas = (nodeId: string) => void request(nodeId, true);

async function request(nodeId: string, refresh: boolean) {
  const entry = entries.get(nodeId) ?? { state: IDLE, startedAt: 0, request: 0 };
  entries.set(nodeId, entry);
  const id = ++entry.request;
  entry.startedAt = Date.now();
  update(entry, { ...entry.state, loading: true });
  try {
    const answer = await api.nodeQuotas(nodeId, refresh);
    const data = { ...answer, providers: shownQuotas(answer.providers) };
    if (id === entry.request) update(entry, { data, loading: false });
  } catch (e) {
    // What was known before stays visible next to the error.
    if (id === entry.request) {
      update(entry, { data: entry.state.data, error: (e as Error).message, loading: false });
    }
  }
}

export const useQuotas = (nodeId: string | undefined): QuotaState =>
  useSyncExternalStore(subscribe, () => (nodeId && entries.get(nodeId)?.state) || IDLE);
