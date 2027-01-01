import { useRef, useState, type KeyboardEvent, type PointerEvent } from "react";

interface Options {
  /** The width shown now. */
  width: number;
  /** 1 when dragging to the right widens, -1 when it narrows. */
  direction: 1 | -1;
  clamp: (width: number) => number;
  /** Shows a width while it is dragged. */
  onPreview: (width: number) => void;
  /** Keeps the width for the next time. */
  onSave: (width: number) => void;
  onDraggingChange?: (dragging: boolean) => void;
}

/** Changes a width with a divider, by pointer or arrow keys. */
export function useWidthDrag({ width, direction, clamp, onPreview, onSave, onDraggingChange }: Options) {
  const [dragging, setDragging] = useState(false);
  const drag = useRef<{ x: number; from: number; width: number } | null>(null);
  const choose = (next: number) => {
    onPreview(next);
    onSave(next);
  };
  const start = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    drag.current = { x: e.clientX, from: width, width };
    setDragging(true);
    onDraggingChange?.(true);
  };
  const move = (e: PointerEvent<HTMLDivElement>) => {
    if (!drag.current) return;
    const next = clamp(drag.current.from + direction * (e.clientX - drag.current.x));
    if (next === drag.current.width) return;
    drag.current.width = next;
    onPreview(next);
  };
  const end = () => {
    const done = drag.current;
    if (!done) return;
    drag.current = null;
    setDragging(false);
    onDraggingChange?.(false);
    if (done.width !== done.from) onSave(done.width);
  };
  const onKeyDown = (e: KeyboardEvent) => {
    const step = { ArrowLeft: -24, ArrowRight: 24 }[e.key];
    if (!step) return;
    e.preventDefault();
    choose(clamp(width + direction * step));
  };
  return {
    dragging,
    choose,
    end,
    handlers: { onPointerDown: start, onPointerMove: move, onPointerUp: end, onPointerCancel: end, onKeyDown },
  };
}
