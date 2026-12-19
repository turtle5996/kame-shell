import { useCallback, useEffect, useRef, useState } from "react";
import { api, onEvent, type Link } from "./api";
import { queueInput, viewportOf, type PageInput } from "./browserPage";
import type { BrowserLog, BrowserState } from "./types";

const CLOSED: BrowserState = { url: "", title: "", active: false, error_count: 0 };

export type Browser = ReturnType<typeof useBrowser>;

const send = (input: PageInput) =>
  "click" in input
    ? api.browserClickAt(input.click.x, input.click.y, input.button)
    : "scroll" in input
      ? api.browserScroll(input.scroll.x, input.scroll.y, input.deltaX, input.deltaY)
      : api.browserKey(input);

/** The AI's Chromium. Its page is watched through `usePageFrames`. */
export function useBrowser(link: Link) {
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

  useEffect(() => {
    if (link !== "online") return;
    let closed = false;
    let latest = 0;
    const load = (next?: BrowserState) => {
      const mine = ++latest;
      const fresh = () => !closed && mine === latest;
      if (next) setState(next);
      // Servers without a browser answer 404; the panel reports that once it is used.
      else api.browserState().then((s) => fresh() && setState(s ?? CLOSED), () => undefined);
      api.browserConsole().then((l) => fresh() && setLogs(l), () => undefined);
    };
    load();
    const stop = onEvent((event) => {
      if (event.type === "browser.updated") load(event.data);
    });
    return () => {
      closed = true;
      stop();
    };
  }, [link]);

  /** Reads back what a request may have changed, and without frames a picture of the page. */
  const reload = useCallback(async (fresh: () => boolean) => {
    const [next, list] = await Promise.allSettled([api.browserState(), api.browserConsole()]);
    if (!fresh()) return;
    if (next.status === "fulfilled") setState(next.value ?? CLOSED);
    if (list.status === "fulfilled") setLogs(list.value);
    if (streams.current) return;
    const active = next.status === "fulfilled" && next.value?.active;
    try {
      const image = active ? await api.browserScreenshot() : undefined;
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
      return run(() => api.browserOpen(url, viewportOf(asMobile)));
    },
    [run, mobile],
  );
  const capture = useCallback(() => run(() => Promise.resolve()), [run]);
  const close = useCallback(() => run(() => api.browserClose()), [run]);

  /** Sends input to the page in order. What is typed while a request is out goes along with the next one. */
  const input = useCallback(
    (item: PageInput) => {
      queue.current = queueInput(queue.current, item);
      if (sending.current) return;
      sending.current = true;
      void (async () => {
        for (let next = queue.current.shift(); next; next = queue.current.shift()) {
          try {
            await send(next);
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

  return {
    link,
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
export function usePageFrames({ link, setStreaming }: Browser, watching: boolean): string | undefined {
  const [frame, setFrame] = useState<string>();
  const shown = useRef<string | undefined>(undefined);
  const show = useCallback((url?: string) => {
    if (shown.current) URL.revokeObjectURL(shown.current);
    shown.current = url;
    setFrame(url);
  }, []);
  useEffect(() => () => show(undefined), [show]);

  useEffect(() => {
    if (!watching || link !== "online") return;
    let socket: WebSocket | undefined;
    let timer = 0;
    let stopped = false;
    let delay = RETRY_FIRST;
    const connect = () => {
      const url = api.browserWsUrl();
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
  }, [watching, link, setStreaming, show]);

  return frame;
}
