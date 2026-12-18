import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";

export type ContextMenuItem =
  | { type: "separator" }
  | {
      type?: "item";
      label: string;
      icon?: ReactNode;
      shortcut?: string;
      danger?: boolean;
      disabled?: boolean;
      onClick: () => void;
    };

/** Space that is kept between the menu and the edges of the window. */
const MARGIN = 8;

/** Where a menu asked for at `x`, `y` fits into the window; its start stays visible if nothing fits. */
export function clampMenuPosition(
  x: number,
  y: number,
  menu: { width: number; height: number },
  viewport: { width: number; height: number },
): { left: number; top: number } {
  const clamp = (at: number, size: number, space: number) =>
    Math.max(MARGIN, Math.min(at, space - size - MARGIN));
  return {
    left: clamp(x, menu.width, viewport.width),
    top: clamp(y, menu.height, viewport.height),
  };
}

/**
 * Whether the menu of the system is of use at this place: for editing a text,
 * or for copying what is selected. Elsewhere it only offers to reload the app.
 */
export function allowsNativeMenu(target: EventTarget | null, selection = ""): boolean {
  if (selection.trim()) return true;
  const element = target as Partial<Element> | null;
  return Boolean(element?.closest?.('input, textarea, [contenteditable="true"]'));
}

/** The next item that can be chosen, going around at the ends; -1 if there is none. */
export function nextMenuItem(items: readonly ContextMenuItem[], from: number, step: 1 | -1): number {
  const count = items.length;
  // Without a choice yet, going up starts at the last item.
  let at = from < 0 && step < 0 ? count : from;
  for (let i = 0; i < count; i++) {
    at = (at + step + count) % count;
    const item = items[at]!;
    if (item.type !== "separator" && !item.disabled) return at;
  }
  return -1;
}

interface Props {
  /** Where it was asked for, in the window. */
  x: number;
  y: number;
  label: string;
  items: readonly ContextMenuItem[];
  onClose: () => void;
}

export function ContextMenu({ x, y, label, items, onClose }: Props) {
  const id = useId();
  const menu = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState({ left: x, top: y });
  const [active, setActive] = useState(-1);

  // Before it is painted, so it never shows up in the wrong place.
  useLayoutEffect(() => {
    const { offsetWidth: width, offsetHeight: height } = menu.current!;
    setPosition(
      clampMenuPosition(x, y, { width, height }, { width: window.innerWidth, height: window.innerHeight }),
    );
  }, [x, y, items]);

  // As a layout effect, it gives the focus back before a field that the choice opens takes it.
  useLayoutEffect(() => {
    const before = document.activeElement;
    const own = menu.current;
    own?.focus({ preventScroll: true });
    return () => {
      // The choice may have moved it already, as opening a chat does.
      if (document.activeElement !== own && document.activeElement !== document.body) return;
      if (before instanceof HTMLElement && before.isConnected) before.focus({ preventScroll: true });
    };
  }, []);

  const choose = (index: number) => {
    const item = items[index];
    if (!item || item.type === "separator" || item.disabled) return;
    onClose();
    item.onClick();
  };

  useEffect(() => {
    const onPointerDown = (e: PointerEvent) => {
      if (!menu.current?.contains(e.target as globalThis.Node)) onClose();
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" || e.key === "Tab") onClose();
      else if (e.key === "ArrowDown") setActive((now) => nextMenuItem(items, now, 1));
      else if (e.key === "ArrowUp") setActive((now) => nextMenuItem(items, now, -1));
      else if (e.key === "Enter" || e.key === " ") {
        if (!e.repeat) choose(active);
      } else return;
      // Escape also leaves the workspace, and Enter would press what has the focus.
      e.preventDefault();
      e.stopPropagation();
    };
    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("blur", onClose);
    window.addEventListener("resize", onClose);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("blur", onClose);
      window.removeEventListener("resize", onClose);
    };
  });

  return createPortal(
    <div
      ref={menu}
      role="menu"
      aria-label={label}
      aria-activedescendant={active >= 0 ? `${id}-${active}` : undefined}
      tabIndex={-1}
      style={position}
      onPointerLeave={() => setActive(-1)}
      onContextMenu={(e) => {
        // Through the portal, it would also reach the row that opened the menu.
        e.preventDefault();
        e.stopPropagation();
      }}
      className="fixed z-50 max-h-[calc(100vh-16px)] max-w-80 min-w-[196px] overflow-y-auto rounded-xl border border-white/10 bg-[#161b20]/95 py-1.5 text-[13px] text-text shadow-2xl outline-none focus:outline-none focus-visible:outline-none backdrop-blur-md"
    >
      {items.map((item, index) =>
        item.type === "separator" ? (
          <div key={index} role="separator" className="mx-2.5 my-1.5 h-px bg-white/8" />
        ) : (
          <button
            key={index}
            id={`${id}-${index}`}
            type="button"
            role="menuitem"
            tabIndex={-1}
            disabled={item.disabled}
            onPointerMove={() => setActive(index)}
            onClick={() => choose(index)}
            className={`mx-1.5 flex w-[calc(100%-0.75rem)] items-center gap-2.5 rounded-md px-2 py-1 text-left disabled:opacity-40 ${
              item.danger ? "text-danger" : ""
            } ${active === index ? (item.danger ? "bg-danger/15" : "bg-white/10") : ""}`}
          >
            {item.icon && (
              <span className={`grid size-4 shrink-0 place-items-center ${item.danger ? "" : "text-muted"}`}>
                {item.icon}
              </span>
            )}
            <span className="min-w-0 flex-1 truncate">{item.label}</span>
            {item.shortcut && <kbd className="font-sans text-[11px] text-muted">{item.shortcut}</kbd>}
          </button>
        ),
      )}
    </div>,
    document.body,
  );
}
