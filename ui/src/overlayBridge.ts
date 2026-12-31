import { invoke, isTauri } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { isLiveBackend } from "./liveAudio";
import {
  OVERLAY_CMD_EVENT,
  OVERLAY_LEVELS_EVENT,
  OVERLAY_STATE_EVENT,
  OVERLAY_VISIBILITY_EVENT,
  eventToShortcut,
  type OverlayCmd,
  type OverlayState,
} from "./overlayProtocol";
import { cubismCoreUrl, getCubismCoreVersion, subscribeCubismCore } from "./characterStore";
import { clampOverlayScale, usePreferences, setPreferences } from "./preferences";
import type { LiveVoice } from "./useLiveVoice";

const LEVEL_MS = 62;

interface Options {
  live: LiveVoice;
  activeNodeName: string;
  defaultBackend: string | null;
}

/** Keeps the floating mini window in step with the call, and obeys its buttons. */
export function useOverlayBridge({ live, activeNodeName, defaultBackend }: Options) {
  const {
    micShortcut,
    liveCallShortcutEnabled,
    liveCallShortcut,
    overlayShortcut,
    overlayEnabled,
    overlayAutoCall,
    overlayAvatar,
    overlayAvatarKind,
    overlayOpacity,
    overlayScale,
    overlayFraming,
  } = usePreferences();
  const coreVersion = useSyncExternalStore(subscribeCubismCore, getCubismCoreVersion);
  const [visible, setVisible] = useState(false);
  const visibleRef = useRef(visible);
  visibleRef.current = visible;
  const wasActiveRef = useRef(live.active);
  const liveRef = useRef(live);
  liveRef.current = live;
  const defaultRef = useRef(defaultBackend);
  defaultRef.current = defaultBackend;
  const autoCallRef = useRef(overlayAutoCall);
  autoCallRef.current = overlayAutoCall;

  const state: OverlayState = {
    status: live.status,
    muted: live.muted,
    backend: live.backend,
    transcript: live.transcript,
    toolStatus: live.toolStatus,
    error: live.error,
    activeNodeName,
    avatar: overlayAvatar,
    avatarKind: overlayAvatarKind || undefined,
    cubismCoreUrl: overlayAvatarKind === "live2d" ? cubismCoreUrl(coreVersion) : undefined,
    opacity: overlayOpacity,
    scale: overlayScale,
    framing: overlayFraming,
    expression: live.expression,
    defaultBackend,
    screenSharing: live.screenSharing,
    noteRecording: live.noteRecording,
    noteTarget: live.noteTarget,
  };
  const stateRef = useRef(state);
  stateRef.current = state;

  useEffect(() => {
    if (!isTauri()) return;
    invoke("overlay_set_shortcut", { shortcut: overlayShortcut, enabled: overlayEnabled }).catch(() => {});
  }, [overlayShortcut, overlayEnabled]);

  // Only during a call, so that other apps keep the keys the rest of the time.
  useEffect(() => {
    if (isTauri()) {
      invoke("mic_set_shortcut", { shortcut: micShortcut, enabled: live.active }).catch((e) => console.warn(e));
      return;
    }
    if (!live.active) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.repeat || eventToShortcut(e) !== micShortcut) return;
      e.preventDefault();
      liveRef.current.toggleMute();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [micShortcut, live.active]);

  const toggleLiveRef = useRef<() => void>(() => {});
  toggleLiveRef.current = () => {
    const l = liveRef.current;
    if (l.active) {
      l.stop();
      return;
    }
    const wanted = isLiveBackend(defaultRef.current)
      ? defaultRef.current
      : isLiveBackend(l.backend)
        ? l.backend
        : "gemini_live";
    l.start(wanted);
  };

  useEffect(() => {
    if (isTauri()) {
      invoke("live_call_set_shortcut", {
        shortcut: liveCallShortcut,
        enabled: liveCallShortcutEnabled,
      }).catch((e) => console.warn(e));
      return;
    }
    if (!liveCallShortcutEnabled) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.repeat || eventToShortcut(e) !== liveCallShortcut) return;
      e.preventDefault();
      toggleLiveRef.current();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [liveCallShortcut, liveCallShortcutEnabled]);

  useEffect(() => {
    if (!isTauri()) return;
    const publish = () => void emit(OVERLAY_STATE_EVENT, stateRef.current).catch(() => {});
    const startLive = () => {
      const l = liveRef.current;
      if (l.active) return;
      const wanted = isLiveBackend(defaultRef.current)
        ? defaultRef.current
        : isLiveBackend(l.backend)
          ? l.backend
          : "gemini_live";
      l.start(wanted);
    };
    const offs = [
      listen<{ visible: boolean }>(OVERLAY_VISIBILITY_EVENT, (e) => {
        const wasVisible = visibleRef.current;
        visibleRef.current = e.payload.visible;
        setVisible(e.payload.visible);
        if (e.payload.visible) {
          publish();
          if (!wasVisible && autoCallRef.current) startLive();
        }
      }),
      listen<OverlayCmd>(OVERLAY_CMD_EVENT, (e) => {
        const l = liveRef.current;
        const cmd = e.payload;
        if (cmd.type === "request_state") publish();
        else if (cmd.type === "start") startLive();
        else if (cmd.type === "stop") l.stop();
        else if (cmd.type === "toggle_call") toggleLiveRef.current();
        else if (cmd.type === "toggle_mute") l.toggleMute();
        else if (cmd.type === "stop_screen_share") l.stopScreenShare();
        else if (cmd.type === "send_text") l.sendText(cmd.text, cmd.attachments);
        else if (cmd.type === "avatar_interaction") l.sendInteraction(cmd.kind);
        else if (cmd.type === "set_scale") setPreferences({ overlayScale: clampOverlayScale(cmd.scale) });
      }),
    ];
    invoke<boolean>("overlay_is_visible").then(setVisible).catch(() => {});
    return () => offs.forEach((p) => void p.then((off) => off()));
  }, []);

  const { status, muted, backend, transcript, toolStatus, error, expression, active, screenSharing, noteRecording, noteTarget } = live;
  useEffect(() => {
    const wasActive = wasActiveRef.current;
    wasActiveRef.current = active;
    if (!isTauri()) return;
    if (wasActive && !active && status === "idle" && visibleRef.current) {
      invoke("overlay_hide").catch(() => {});
    }
  }, [active, status]);
  useEffect(() => {
    if (!isTauri()) return;
    void emit(OVERLAY_STATE_EVENT, stateRef.current).catch(() => {});
  }, [status, muted, backend, transcript, toolStatus, error, expression, activeNodeName, overlayAvatar, overlayAvatarKind, coreVersion, overlayOpacity, overlayScale, overlayFraming, defaultBackend, screenSharing, noteRecording, noteTarget]);

  const sending = visible && live.active;
  useEffect(() => {
    if (!isTauri() || !sending) return;
    const id = setInterval(() => void emit(OVERLAY_LEVELS_EVENT, liveRef.current.levels()).catch(() => {}), LEVEL_MS);
    return () => clearInterval(id);
  }, [sending]);
}
