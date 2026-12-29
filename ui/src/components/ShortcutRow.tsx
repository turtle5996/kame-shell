import { invoke, isTauri } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { eventToShortcut, formatShortcut } from "../overlayProtocol";
import { BUTTON, Row } from "./SettingsParts";

interface Props {
  title: string;
  hint: string;
  value: string;
  fallback: string;
  /** The app's other global shortcuts, which may not be registered at the moment. */
  taken: string | readonly string[];
  /** Registers the shortcut in the desktop app, and fails when it cannot be used. */
  command: "overlay_set_shortcut" | "mic_set_shortcut" | "live_call_set_shortcut";
  enabled: boolean;
  onChange: (shortcut: string) => void;
}

/** A global shortcut that is changed by pressing the new one. */
export function ShortcutRow({ title, hint, value, fallback, taken, command, enabled, onChange }: Props) {
  const [recording, setRecording] = useState(false);
  const [error, setError] = useState("");

  const choose = useCallback(
    (next: string) => {
      setRecording(false);
      setError("");
      if (next === value) return;
      const takenList = Array.isArray(taken) ? taken : [taken];
      if (takenList.includes(next)) return setError("이미 다른 기능에서 쓰는 단축키입니다.");
      if (!isTauri()) return onChange(next);
      invoke(command, { shortcut: next, enabled }).then(
        () => onChange(next),
        (err: unknown) => setError(String(err)),
      );
    },
    [value, taken, command, enabled, onChange],
  );

  useEffect(() => {
    if (!recording) return;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") return setRecording(false);
      const next = eventToShortcut(e);
      if (next) choose(next);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [recording, choose]);

  return (
    <Row title={title} hint={error ? <span className="text-danger">{error}</span> : hint}>
      <div className="flex items-center gap-2">
        <button type="button" className={BUTTON} onClick={() => setRecording((r) => !r)} aria-pressed={recording}>
          {recording ? "키를 누르세요…" : formatShortcut(value)}
        </button>
        <button type="button" className={BUTTON} disabled={value === fallback} onClick={() => choose(fallback)}>
          기본값
        </button>
      </div>
    </Row>
  );
}
