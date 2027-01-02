import { useEffect, useRef, useState } from "react";
import { call, runDirectComputerUse, warmComputerUse } from "./api";
import { classifyUtterance, silentContext } from "./directCuRouter";
import { showNotch, type TaskControl, type ComputerApproval } from "./pointerBridge";
import { getPreferences, setPreferences, usePreferences } from "./preferences";
import type { DirectCuNotch, VoiceSettings } from "./types";
import type { LiveVoice } from "./useLiveVoice";
import { recognize, record } from "./useVoice";

function tick(hz: number) {
  if (!getPreferences().directCuSound || !window.AudioContext) return;
  try {
    const audio = new AudioContext();
    const tone = audio.createOscillator();
    const gain = audio.createGain();
    tone.frequency.value = hz;
    gain.gain.setValueAtTime(0.035, audio.currentTime);
    gain.gain.exponentialRampToValueAtTime(0.0001, audio.currentTime + 0.09);
    tone.connect(gain).connect(audio.destination);
    tone.start();
    tone.stop(audio.currentTime + 0.1);
    window.setTimeout(() => void audio.close(), 500);
  } catch { /* Feedback is optional. */ }
}

type Notice = Omit<DirectCuNotch, "focus">;
export function useDirectCu(
  node: string | null | undefined, settings: VoiceSettings, live: LiveVoice,
  approvals: ComputerApproval[], taskControl: { current: TaskControl | null },
) {
  const { directCuEnabled: enabled, directCuFocus: focus } = usePreferences();
  const { language, stt_backend } = settings;
  const paused = live.active && (live.speaking || live.muted);
  const latest = useRef({ live, settings, approvals });
  latest.current = { live, settings, approvals };
  const [interim, setInterim] = useState("");
  const [notice, setNotice] = useState<Notice>();
  const [error, setError] = useState("");
  const running = useRef(0);
  const callSession = useRef(0);
  useEffect(() => { callSession.current++; }, [live.active]);
  const generation = useRef(0);
  const timer = useRef<number | undefined>(undefined);

  useEffect(() => {
    if (!enabled || !node) return;
    void warmComputerUse(node).catch(() => {}); // A cold run can still succeed.
    tick(560);
    return () => {
      generation.current++;
      running.current = 0;
      clearTimeout(timer.current);
      setNotice(undefined);
    };
  }, [enabled, node]);

  useEffect(() => {
    if (!enabled) return;
    const state: Notice = !node ? { tone: "error", label: "기기 연결 대기" }
      : error ? { tone: "error", label: error }
      : interim ? { tone: "listen", label: "듣는 중 · " + interim }
      : notice ?? { tone: "idle", label: paused ? "듣기 일시 정지" : "대기 중" };
    showNotch({ focus, ...state });
  }, [enabled, focus, node, paused, error, interim, notice]);
  useEffect(() => {
    if (!enabled) showNotch(null);
    else return () => showNotch(null);
  }, [enabled]);

  useEffect(() => {
    if (!enabled || !node || paused) return;
    let stopped = false;
    let capture: ReturnType<typeof recognize> | undefined;
    let retry: number;
    const session = generation.current;
    const show = (label: string, tone: Notice["tone"]) => {
      if (session !== generation.current) return;
      clearTimeout(timer.current);
      setNotice({ label, tone });
      if (tone !== "busy") timer.current = window.setTimeout(() => setNotice(undefined), 2000);
    };
    const route = async (text: string) => {
      const { live, settings, approvals } = latest.current;
      const prefs = getPreferences();
      const approval = approvals.find((a) => !a.dismiss && a.nodeId === node);
      const abort = taskControl.current?.();
      const intent = classifyUtterance(text, {
        focus: prefs.directCuFocus, characterName: settings.live_character_name,
        liveWakeMode: prefs.directCuLiveWake, hasPendingApproval: !!approval,
        isTaskRunning: !!abort || running.current > 0,
      });
      switch (intent.kind) {
        case "ignore": return;
        case "direct_cu":
          if (!intent.active) {
            if (abort) void abort();
            else if (running.current > 0) {
              void call("POST", `/nodes/${encodeURIComponent(node)}/computer/control`, { action: "abort" }).catch(() => {});
            }
            return setPreferences({ directCuEnabled: false, directCuFocus: false });
          }
          show("대기 중", "idle");
          return;
        case "focus": return setPreferences({ directCuFocus: intent.active });
        case "approval": return approval?.answer(intent.decision);
        case "abort":
          return abort ? abort() : call("POST", `/nodes/${encodeURIComponent(node)}/computer/control`, { action: "abort" });
        case "live":
          if (live.active) live.sendText(intent.text);
          return;
        case "cu": {
          const callId = callSession.current;
          running.current++;
          show("즉시 실행 중…", "busy");
          try {
            const result = await runDirectComputerUse(node, intent.goal, "voice");
            if (live.active && callId === callSession.current) {
              live.sendSilentContext(silentContext(intent.goal, result.summary));
            }
            if (session !== generation.current) return;
            tick(result.reflex ? 880 : 740);
            show((result.ok ? "완료 · " : "실패 · ") + result.summary, result.ok ? "done" : "error");
          } finally {
            if (session === generation.current) running.current--;
          }
        }
      }
    };
    const listen = async () => {
      if (stopped) return;
      try {
        capture = stt_backend === "browser"
          ? recognize(language, true, (text) => { if (!stopped) setInterim(text); })
          : record(language, true, () => { if (!stopped) setInterim("인식 중…"); });
        const text = await capture.text;
        if (stopped) return;
        setError("");
        setInterim("");
        // Keep listening for approval, steering and stop while the request is in flight.
        if (text && getPreferences().directCuEnabled) void route(text).catch((e) => show(String(e), "error"));
        retry = window.setTimeout(listen, 150);
      } catch (e) {
        if (stopped) return;
        setError((e as Error).message);
        retry = window.setTimeout(listen, 5000);
      }
    };
    retry = window.setTimeout(listen, 200);
    return () => {
      stopped = true;
      clearTimeout(retry);
      capture?.cancel();
      setInterim("");
      setError("");
    };
  }, [enabled, node, paused, language, stt_backend, taskControl]);
}
