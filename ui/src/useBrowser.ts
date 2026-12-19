import { useCallback, useEffect, useRef, useState } from "react";
import { api, onEvent, type Link } from "./api";
import { queueInput, viewportOf, type PageInput } from "./browserPage";
import type { BrowserLog, BrowserState } from "./types";

const CLOSED: BrowserState = { url: "", title: "", active: false, error_count: 0 };

export type Browser = ReturnType<typeof useBrowser>;

const send = (nodeId: string | undefined, input: PageInput) =>
  "click" in input
    ? api.browserClickAt(nodeId, input.click.x, input.click.y, input.button)
    : "scroll" in input
      ? api.browserScroll(nodeId, input.scroll.x, input.scroll.y, input.deltaX, input.deltaY)
      : api.browserKey(nodeId, input);

/** At most this often, what the frames show is also read as the address, title and console. */
const REFRESH_GAP = 1000;

/**
 * The AI's Chromium, on the node the AI works on (`setNode`, the server's own
 * until one is set). Its page is watched through `usePageFrames`.
 */
export function useBrowser(link: Link) {
  const [nodeId, setNodeId] = useState<string>();
  const node = useRef<string | undefined>(undefined);
  const [state, setState] = useState(CLOSED);
  const [logs, setLogs] = useState<BrowserLog[]>([]);
  /** Only for servers without a stream of frames: a picture taken after each request. */
  const [shot, setShot] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [mobile, setMobile] = useState(false);
  /** Frames arrive by themselves; false once the server turned out to have none. */
  const [streaming, setStreamingState] = useState(true);
  const streams = useRef(true);
  /** Only the newest request may change what is shown. */
  const turn = useRef(0);
  /** Input waiting for the request before it. */
  const queue = useRef<PageInput[]>([]);
  const sending = useRef(false);

  /** Shows the browser of another node; what is shown of the one before is dropped. */
  const setNode = useCallback((id?: string) => {
    if (id === node.current) return;
    node.current = id;
    turn.current++;
    queue.current = [];
    setNodeId(id);
    setState(CLOSED);
    setLogs([]);
    setShot(undefined);
    setError("");
  }, []);

  useEffect(() => {
    if (link !== "online") return;
    let closed = false;
    let latest = 0;
    const load = (next?: BrowserState) => {
      const mine = ++latest;
      const fresh = () => !closed && mine === latest;
      if (next) setState(next);
      // Servers without a browser answer 404; the panel reports that once it is used.
      else api.browserState(nodeId).then((s) => fresh() && setState(s ?? CLOSED), () => undefined);
      api.browserConsole(nodeId).then((l) => fresh() && setLogs(l), () => undefined);
    };
    load();
    const stop = onEvent((event) => {
      // Events only tell of the server's own browser, which may not be the one shown.
      if (event.type === "browser.updated") load(nodeId ? undefined : event.data);
    });
    return () => {
      closed = true;
      stop();
    };
  }, [link, nodeId]);

  /** Reads back what a request may have changed, and without frames a picture of the page. */
  const reload = useCallback(async (fresh: () => boolean) => {
    const at = node.current;
    const [next, list] = await Promise.allSettled([api.browserState(at), api.browserConsole(at)]);
    if (!fresh()) return;
    if (next.status === "fulfilled") setState(next.value ?? CLOSED);
    if (list.status === "fulfilled") setLogs(list.value);
    if (streams.current) return;
    const active = next.status === "fulfilled" && next.value?.active;
    try {
      const image = active ? await api.browserScreenshot(at) : undefined;
      if (fresh()) setShot(image);
    } catch {
      // the picture before is still good
    }
  }, []);

  /** Runs one request that changes the page as a whole. */
  const run = useCallback(
    async (work: () => Promise<unknown>) => {
      const mine = ++turn.current;
      const fresh = () => mine === turn.current;
      setBusy(true);
      setError("");
      try {
        await work();
      } catch (e) {
        if (fresh()) setError((e as Error).message);
      }
      // Also after a failure: the page may have opened before something else failed.
      await reload(fresh);
      if (fresh()) setBusy(false);
    },
    [reload],
  );

  /** Opens a page in the AI's Chromium, in the size given or the one chosen last. */
  const open = useCallback(
    (url: string, asMobile = mobile) => {
      setMobile(asMobile);
      setState((s) => ({ ...s, url }));
      return run(() => api.browserOpen(node.current, url, viewportOf(asMobile)));
    },
    [run, mobile],
  );
  const capture = useCallback(() => run(() => Promise.resolve()), [run]);
  const close = useCallback(() => run(() => api.browserClose(node.current)), [run]);

  /** Sends input to the page in order. What is typed while a request is out goes along with the next one. */
  const input = useCallback(
    (item: PageInput) => {
      queue.current = queueInput(queue.current, item);
      if (sending.current) return;
      sending.current = true;
      void (async () => {
        for (let next = queue.current.shift(); next; next = queue.current.shift()) {
          try {
            await send(node.current, next);
            setError("");
          } catch (e) {
            setError((e as Error).message);
          }
        }
        sending.current = false;
        const mine = turn.current;
        await reload(() => mine === turn.current && !sending.current);
      })();
    },
    [reload],
  );

  const setStreaming = useCallback((next: boolean) => {
    streams.current = next;
    setStreamingState(next);
  }, []);

  /** The page changed, maybe by the AI, whose actions only the node itself announces. */
  const lastRefresh = useRef(0);
  const refreshTimer = useRef(0);
  const refresh = useCallback(() => {
    if (refreshTimer.current) return;
    const wait = Math.max(0, lastRefresh.current + REFRESH_GAP - Date.now());
    refreshTimer.current = window.setTimeout(() => {
      refreshTimer.current = 0;
      lastRefresh.current = Date.now();
      const mine = turn.current;
      void reload(() => mine === turn.current && !sending.current);
    }, wait);
  }, [reload]);
  useEffect(() => () => clearTimeout(refreshTimer.current), []);

  return {
    link,
    nodeId,
    setNode,
    refresh,
    state,
    logs,
    shot,
    busy,
    error,
    mobile,
    streaming,
    setMobile,
    setStreaming,
    open,
    capture,
    input,
    close,
  };
}

/** Delay before a dropped stream is opened again; it doubles up to the longest. */
const RETRY_FIRST = 500;
const RETRY_LONGEST = 10_000;

/**
 * Frames of the AI's page while `watching`: an object URL of the newest, or
 * undefined while there is none. Older servers without a stream fall back to pictures.
 */
export function usePageFrames(
  { link, nodeId, setStreaming, refresh }: Browser,
  watching: boolean,
): string | undefined {
  const [frame, setFrame] = useState<string>();
  const shown = useRef<string | undefined>(undefined);
  const show = useCallback((url?: string) => {
    if (shown.current) URL.revokeObjectURL(shown.current);
    shown.current = url;
    setFrame(url);
  }, []);
  useEffect(() => () => show(undefined), [show]);
  // What another node's browser showed.
  useEffect(() => show(undefined), [nodeId, show]);

  useEffect(() => {
    if (!watching || link !== "online") return;
    let socket: WebSocket | undefined;
    let timer = 0;
    let stopped = false;
    let delay = RETRY_FIRST;
    const connect = () => {
      const url = api.browserWsUrl(nodeId);
      if (!url) return;
      let opened = false;
      const ws = new WebSocket(url);
      socket = ws;
      ws.onopen = () => {
        opened = true;
        delay = RETRY_FIRST;
        setStreaming(true);
      };
      ws.onmessage = ({ data }) => {
        if (stopped) return;
        if (data instanceof Blob) show(URL.createObjectURL(data.slice(0, data.size, "image/jpeg")));
        else if (/"type"\s*:\s*"closed"/.test(data as string)) show(undefined);
        else return;
        refresh();
      };
      ws.onclose = () => {
        if (stopped) return;
        // Refused outright: a server from before the stream.
        if (!opened) setStreaming(false);
        timer = window.setTimeout(connect, delay);
        delay = Math.min(delay * 2, RETRY_LONGEST);
      };
    };
    connect();
    return () => {
      stopped = true;
      clearTimeout(timer);
      socket?.close();
    };
  }, [watching, link, nodeId, setStreaming, refresh, show]);

  return frame;
}
