import { useCallback, useEffect, useRef, useState } from "react";
import { api, onEvent, type BrowserKeyInput, type Link } from "./api";
import type { Point } from "./browserPage";
import type { BrowserLog, BrowserState, BrowserViewport } from "./types";

const CLOSED: BrowserState = { url: "", title: "", active: false, error_count: 0 };

/** How often, and how far apart, a page that is still loading is captured again. */
const RECAPTURES = 4;
const RECAPTURE_DELAY = 1000;

export type BrowserMode = "live" | "capture";
export type Browser = ReturnType<typeof useBrowser>;

/** The AI's Chromium, plus the live preview, which is an iframe of this window only. */
export function useBrowser(link: Link) {
  const [state, setState] = useState(CLOSED);
  const [logs, setLogs] = useState<BrowserLog[]>([]);
  const [shot, setShot] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [mode, setMode] = useState<BrowserMode>("live");
  const [mobile, setMobile] = useState(false);
  const [liveUrl, setLiveUrl] = useState("");
  /** Only the newest request may change what is shown. */
  const turn = useRef(0);
  /** Input reaches the page in the order it was made. */
  const inputs = useRef<Promise<unknown>>(Promise.resolve());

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

  /** Runs one request at the Chromium and reloads what it may have changed. */
  const run = useCallback(async (work: (newest: () => boolean) => Promise<string | undefined>) => {
    const mine = ++turn.current;
    setBusy(true);
    setError("");
    try {
      const image = await work(() => mine === turn.current);
      if (mine === turn.current) setShot(image);
    } catch (e) {
      if (mine === turn.current) setError((e as Error).message);
    }
    // Also after a failure: the page may have opened before its capture failed.
    const [next, list] = await Promise.allSettled([api.browserState(), api.browserConsole()]);
    if (mine !== turn.current) return;
    if (next.status === "fulfilled") setState(next.value ?? CLOSED);
    if (list.status === "fulfilled") setLogs(list.value);
    setBusy(false);

    // The picture may have been taken too early.
    let loading = next.status === "fulfilled" && next.value?.loading;
    for (let i = 0; loading && i < RECAPTURES; i++) {
      await new Promise((resolve) => setTimeout(resolve, RECAPTURE_DELAY));
      if (mine !== turn.current) return;
      try {
        const image = await api.browserScreenshot();
        const now = await api.browserState();
        if (mine !== turn.current) return;
        setShot(image);
        setState(now ?? CLOSED);
        loading = now?.loading;
      } catch {
        return; // the picture before is still good
      }
    }
  }, []);

  /** Opens a page in the AI's Chromium and shows it. */
  const open = useCallback(
    (url: string, viewport: BrowserViewport) => {
      setMode("capture");
      setMobile(viewport.mobile);
      setState((s) => ({ ...s, url }));
      return run(async () => {
        await api.browserOpen(url, viewport);
        return api.browserScreenshot();
      });
    },
    [run],
  );
  const capture = useCallback(() => run(() => api.browserScreenshot()), [run]);
  /** Sends input to the page and shows what came of it. */
  const act = useCallback(
    (send: () => Promise<unknown>) =>
      run(async (newest) => {
        const sent = inputs.current.then(send);
        inputs.current = sent.catch(() => undefined);
        await sent;
        // While more input waits, only its picture will be shown.
        return newest() ? api.browserScreenshot() : undefined;
      }),
    [run],
  );
  const clickAt = useCallback(({ x, y }: Point) => act(() => api.browserClickAt(x, y)), [act]);
  const scroll = useCallback(
    ({ x, y }: Point, deltaX: number, deltaY: number) =>
      act(() => api.browserScroll(x, y, deltaX, deltaY)),
    [act],
  );
  const press = useCallback((input: BrowserKeyInput) => act(() => api.browserKey(input)), [act]);
  const close = useCallback(
    () =>
      run(async () => {
        await api.browserClose();
        return undefined;
      }),
    [run],
  );

  return {
    state,
    logs,
    shot,
    busy,
    error,
    mode,
    mobile,
    liveUrl,
    setMode,
    setMobile,
    setLiveUrl,
    open,
    capture,
    clickAt,
    scroll,
    press,
    close,
  };
}
