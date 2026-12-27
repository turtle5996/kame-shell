import { StrictMode, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { isTauri } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { App } from "./App";
import { PointerApp } from "./components/PointerApp";
import { OverlayApp } from "./components/OverlayApp";
import { allowsNativeMenu } from "./components/ContextMenu";
// Loading this also applies the saved text size, before anything is drawn.
import { getPreferences, setPreferences, usePreferences } from "./preferences";
import "./styles.css";
import { changeFontScale, useFontScaleShortcuts } from "./useFontScale";

// A file dropped next to a conversation must not replace the app with its content.
for (const type of ["dragover", "drop"] as const) {
  window.addEventListener(type, (e) => {
    if (e.defaultPrevented || !e.dataTransfer?.types.includes("Files")) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "none";
  });
}

// The menu of the webview offers to reload the app, so it only shows up where it helps with a text.
window.addEventListener("contextmenu", (e) => {
  if (e.defaultPrevented) return;
  const selection = window.getSelection()?.toString();
  if (allowsNativeMenu(e.target, selection)) return;
  // The terminal has just moved its input below the pointer, for this menu to copy and paste.
  if (allowsNativeMenu(document.elementFromPoint(e.clientX, e.clientY))) return;
  e.preventDefault();
});

const TOAST_MS = 1200;

/** The text size shortcuts, and a short note of the size they led to. */
function FontScaleController() {
  const { fontScale } = usePreferences();
  // Counts key presses, so that each one keeps the note up for the full time.
  const [presses, setPresses] = useState(0);
  const [visible, setVisible] = useState(false);

  useFontScaleShortcuts((change) => {
    setPreferences({ fontScale: changeFontScale(getPreferences().fontScale, change) });
    setPresses((n) => n + 1);
    setVisible(true);
  });

  useEffect(() => {
    if (presses === 0) return;
    const timer = setTimeout(() => setVisible(false), TOAST_MS);
    return () => clearTimeout(timer);
  }, [presses]);

  return (
    <div
      role="status"
      className={`pointer-events-none fixed right-4 bottom-10 z-50 rounded-full border border-white/10 bg-panel/80 px-3 py-1 text-xs text-text tabular-nums shadow-lg shadow-black/40 backdrop-blur-md transition-opacity duration-300 ${
        visible ? "opacity-100" : "opacity-0"
      }`}
    >
      {presses > 0 && `텍스트 크기 ${fontScale}%`}
    </div>
  );
}

const isOverlay =
  (isTauri() && getCurrentWindow().label === "overlay") ||
  new URLSearchParams(location.search).get("window") === "overlay";

const isPointer =
  (isTauri() && getCurrentWindow().label === "pointer") ||
  new URLSearchParams(location.search).get("window") === "pointer";

if (isOverlay || isPointer) {
  document.documentElement.dataset.overlay = "true";
  document.documentElement.style.fontSize = "16px";
  document.documentElement.style.background = "transparent";
  document.body.style.background = "transparent";
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    {isPointer ? (
      <PointerApp />
    ) : isOverlay ? (
      <OverlayApp />
    ) : (
      <>
        <App />
        <FontScaleController />
      </>
    )}
  </StrictMode>,
);
