import { getVersion } from "@tauri-apps/api/app";
import { isTauri } from "@tauri-apps/api/core";
import { relaunch } from "@tauri-apps/plugin-process";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { useCallback, useEffect, useState } from "react";
import { BUTTON, Card, PRIMARY, Row } from "./SettingsParts";

type State =
  | { kind: "checking" }
  | { kind: "current" }
  | { kind: "available"; update: Update }
  | { kind: "installing"; percent?: number }
  | { kind: "failed"; message: string };

/** The desktop app itself, which updates from the latest GitHub release. */
export function AppUpdate({ active }: { active: boolean }) {
  const [version, setVersion] = useState<string>();
  const [state, setState] = useState<State>({ kind: "checking" });

  const look = useCallback(async () => {
    setState({ kind: "checking" });
    try {
      const update = await check();
      setState(update ? { kind: "available", update } : { kind: "current" });
    } catch (e) {
      setState({ kind: "failed", message: e instanceof Error ? e.message : String(e) });
    }
  }, []);

  useEffect(() => {
    if (!isTauri() || !active) return;
    void getVersion().then(setVersion, () => undefined);
    void look();
  }, [active, look]);

  if (!isTauri()) return null;

  const install = async (update: Update) => {
    let total = 0;
    let received = 0;
    setState({ kind: "installing" });
    try {
      await update.downloadAndInstall((event) => {
        if (event.event === "Started") total = event.data.contentLength ?? 0;
        if (event.event === "Progress") {
          received += event.data.chunkLength;
          if (total > 0) setState({ kind: "installing", percent: Math.floor((received / total) * 100) });
        }
      });
      // The server inside the app starts again with it.
      await relaunch();
    } catch (e) {
      setState({ kind: "failed", message: e instanceof Error ? e.message : String(e) });
    }
  };

  const hint =
    state.kind === "checking"
      ? "새 버전을 확인하는 중…"
      : state.kind === "current"
        ? "최신 버전입니다."
        : state.kind === "available"
          ? `v${state.update.version}이 있습니다. 설치하면 앱·서버·kame CLI가 함께 업데이트되고 다시 시작됩니다.`
          : state.kind === "installing"
            ? `설치 중${state.percent === undefined ? "…" : ` ${state.percent}%`}`
            : `확인하지 못했습니다: ${state.message}`;

  return (
    <Card title="이 앱" keywords="앱 업데이트 데스크톱 자동 업데이트 릴리스">
      <Row
        title={version ? `kame-shell v${version}` : "kame-shell"}
        hint={<span className={state.kind === "available" ? "text-amber-300" : undefined}>{hint}</span>}
      >
        {state.kind === "available" ? (
          <button type="button" onClick={() => void install(state.update)} className={PRIMARY}>
            설치 후 재시작
          </button>
        ) : (
          <button
            type="button"
            disabled={state.kind === "checking" || state.kind === "installing"}
            onClick={() => void look()}
            className={BUTTON}
          >
            확인
          </button>
        )}
      </Row>
    </Card>
  );
}
