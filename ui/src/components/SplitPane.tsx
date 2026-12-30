import { useEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";

interface Props {
  /** Where the width is kept in `localStorage`. */
  storageKey: string;
  left: ReactNode;
  right: ReactNode;
  defaultWidth?: number;
  minWidth?: number;
  /** A frame must let the pointer through meanwhile, or the drag stalls over it. */
  onDraggingChange?: (dragging: boolean) => void;
}

const MAX_SHARE = 0.65;

/** Two panes with a divider to drag between them. In a narrow window, one above the other. */
export function SplitPane({ storageKey, left, right, defaultWidth = 340, minWidth = 220, onDraggingChange }: Props) {
  const container = useRef<HTMLDivElement>(null);
  const [available, setAvailable] = useState(window.innerWidth);
  useEffect(() => {
    const el = container.current;
    if (!el) return;
    const observer = new ResizeObserver(() => setAvailable(el.clientWidth));
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  /** The width the user chose. A small window only limits what is shown. */
  const [preferred, setPreferred] = useState(() => {
    try {
      const stored = Number(localStorage.getItem(storageKey));
      return Number.isFinite(stored) && stored > 0 ? stored : defaultWidth;
    } catch {
      return defaultWidth;
    }
  });
  const max = Math.max(minWidth, Math.floor(available * MAX_SHARE));
  const clamp = (next: number) => Math.round(Math.min(Math.max(next, minWidth), max));
  const width = clamp(preferred);

  const save = (next: number) => {
    try {
      localStorage.setItem(storageKey, String(next));
    } catch {
      // Without storage it lasts until the view closes.
    }
  };
  const choose = (next: number) => {
    setPreferred(next);
    save(next);
  };

  const [dragging, setDragging] = useState(false);
  const drag = useRef<{ x: number; from: number; width: number } | null>(null);
  const startResize = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    drag.current = { x: e.clientX, from: width, width };
    setDragging(true);
    onDraggingChange?.(true);
  };
  const resize = (e: PointerEvent<HTMLDivElement>) => {
    if (!drag.current) return;
    const next = clamp(drag.current.from + e.clientX - drag.current.x);
    if (next === drag.current.width) return;
    drag.current.width = next;
    setPreferred(next);
  };
  const endResize = () => {
    const done = drag.current;
    if (!done) return;
    drag.current = null;
    setDragging(false);
    onDraggingChange?.(false);
    if (done.width !== done.from) save(done.width);
  };
  const onResizeKey = (e: KeyboardEvent) => {
    const step = { ArrowLeft: -24, ArrowRight: 24 }[e.key];
    if (!step) return;
    e.preventDefault();
    choose(clamp(width + step));
  };

  return (
    <div
      ref={container}
      style={{ "--split-width": `${width}px` } as CSSProperties}
      className="flex min-h-0 flex-1 flex-col md:flex-row"
    >
      <div className="flex min-h-0 flex-1 flex-col border-b border-line md:w-(--split-width) md:flex-none md:border-r md:border-b-0">
        {left}
      </div>
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label="목록 너비 조절"
        aria-valuenow={width}
        aria-valuemin={minWidth}
        aria-valuemax={max}
        tabIndex={0}
        title="드래그하여 너비 조절 · 더블클릭하면 기본 너비"
        onPointerDown={startResize}
        onPointerMove={resize}
        onPointerUp={endResize}
        onPointerCancel={endResize}
        onLostPointerCapture={endResize}
        onDoubleClick={() => choose(defaultWidth)}
        onKeyDown={onResizeKey}
        className="group relative z-10 -mx-1 hidden w-2 shrink-0 cursor-ew-resize touch-none justify-center select-none md:flex"
      >
        <span
          className={`w-0.5 transition-colors ${dragging ? "bg-shell" : "group-hover:bg-shell/70 group-focus-visible:bg-shell/70"}`}
        />
      </div>
      <div className="flex min-h-0 min-w-0 flex-1 flex-col">{right}</div>
    </div>
  );
}
