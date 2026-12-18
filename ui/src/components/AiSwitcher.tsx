import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import type { AiProfile } from "../types";
import { Badge } from "./Badge";

interface Props {
  profile: AiProfile;
  /** The AIs to choose from, including the current one. */
  profiles: AiProfile[];
  onSelect: (profile: AiProfile) => void;
}

/** The name of the AI in a workspace; opens a menu to hand the workspace to another one. */
export function AiSwitcher({ profile, profiles, onSelect }: Props) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    menu.current?.querySelector<HTMLElement>('[aria-checked="true"]')?.focus();
    const onPointer = (e: PointerEvent) => {
      if (!root.current?.contains(e.target as globalThis.Node)) setOpen(false);
    };
    // Capture phase, so Escape closes the menu before it can leave the workspace.
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      setOpen(false);
      trigger.current?.focus();
    };
    document.addEventListener("pointerdown", onPointer);
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("pointerdown", onPointer);
      document.removeEventListener("keydown", onKey, true);
    };
  }, [open]);

  const move = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Tab") return setOpen(false);
    const items = [...e.currentTarget.querySelectorAll<HTMLElement>("button")];
    const at = items.indexOf(document.activeElement as HTMLElement);
    const next = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: items.length - 1 }[e.key];
    if (next === undefined) return;
    e.preventDefault();
    items.at(next % items.length)?.focus();
  };

  return (
    <div ref={root} className="relative min-w-0">
      <h1 className="text-sm font-semibold">
        <button
          ref={trigger}
          type="button"
          aria-haspopup="menu"
          aria-expanded={open}
          title="이 작업 공간의 AI 전환"
          onClick={() => setOpen((o) => !o)}
          className={`flex max-w-full items-center gap-2 rounded-md border border-line px-2 py-1 hover:bg-raised ${
            open ? "bg-raised" : ""
          }`}
        >
          <span aria-hidden className="size-2.5 shrink-0 rounded-full" style={{ background: profile.color }} />
          <span className="min-w-0 truncate">{profile.name}</span>
          <Badge backend={profile.backend_type} color={profile.color} />
          <span aria-hidden className="shrink-0 text-xs text-muted">
            ▾
          </span>
        </button>
      </h1>
      {open && (
        <div
          ref={menu}
          role="menu"
          aria-label="AI 선택"
          onKeyDown={move}
          className="absolute top-full left-0 z-30 mt-1 max-h-[60vh] w-64 overflow-y-auto rounded-xl border border-line bg-raised p-1.5 shadow-xl shadow-black/50"
        >
          {profiles.map((p) => {
            const selected = p.id === profile.id;
            return (
              <button
                key={p.id}
                type="button"
                role="menuitemradio"
                aria-checked={selected}
                tabIndex={-1}
                onClick={() => {
                  setOpen(false);
                  if (selected) trigger.current?.focus();
                  else onSelect(p);
                }}
                className={`flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left hover:bg-line ${
                  selected ? "bg-line/60" : ""
                }`}
              >
                <span aria-hidden className="size-2.5 shrink-0 rounded-full" style={{ background: p.color }} />
                <span className="min-w-0 truncate">{p.name}</span>
                <Badge backend={p.backend_type} color={p.color} />
                {selected && (
                  <span aria-hidden className="ml-auto shrink-0 font-semibold text-shell">
                    ✓
                  </span>
                )}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
