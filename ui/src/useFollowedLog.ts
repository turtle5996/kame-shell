import { useCallback, useEffect, useRef, type UIEvent } from "react";

/** A log that stays at its end unless the user has scrolled up to read. */
export function useFollowedLog() {
  const log = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const following = useRef(true);
  const follow = useCallback(() => {
    const el = log.current;
    if (el && following.current) el.scrollTop = el.scrollHeight;
  }, []);
  // Cards at the end come, go and unfold on their own.
  useEffect(() => {
    if (!content.current) return;
    const observer = new ResizeObserver(follow);
    observer.observe(content.current);
    return () => observer.disconnect();
  }, [follow]);
  const onScroll = useCallback((e: UIEvent<HTMLDivElement>) => {
    const el = e.currentTarget;
    // Hidden, it has no size that would tell where the reader is.
    if (el.clientHeight === 0) return;
    following.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
  }, []);
  return { log, content, following, follow, onScroll };
}
