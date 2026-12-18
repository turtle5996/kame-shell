import { useCallback, useEffect, useState } from "react";
import {
  checkMacosPermissions,
  openMacosPrivacy,
  type MacosPermissions,
  type PrivacyPane,
} from "../macosPermissions";
import { Block, BUTTON, Card, OutcomeText, Row } from "./SettingsParts";

const ROWS: readonly {
  pane: PrivacyPane;
  title: string;
  hint: string;
  granted: (permissions: MacosPermissions) => boolean | null;
}[] = [
  {
    pane: "full_disk",
    title: "전체 디스크 접근 권한 (권장)",
    hint: "켜두면 다운로드·문서 폴더 접근 팝업이 다시는 뜨지 않습니다.",
    granted: (p) => p.full_disk_access,
  },
  {
    pane: "accessibility",
    title: "손쉬운 사용",
    hint: "AI가 화면 클릭·키보드 입력(Computer Use)을 할 때 필요합니다.",
    granted: (p) => p.accessibility,
  },
  {
    pane: "screen",
    title: "화면 기록",
    hint: "AI가 화면 스크린샷을 볼 때 필요합니다.",
    granted: (p) => p.screen_recording,
  },
  {
    pane: "microphone",
    title: "마이크",
    hint: "음성 입력 및 실시간 라이브 통화에 필요합니다.",
    granted: (p) => p.microphone,
  },
];

/** What macOS allows this app. Renders nothing outside of the macOS desktop app. */
export function MacosPermissionsCard() {
  const [permissions, setPermissions] = useState<MacosPermissions | null>(null);
  const [error, setError] = useState("");

  const attempt = useCallback(async (job: () => Promise<void>) => {
    try {
      await job();
      setError("");
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }, []);
  const check = useCallback(
    () => attempt(async () => setPermissions(await checkMacosPermissions())),
    [attempt],
  );

  // Coming back from the System Settings focuses the window.
  useEffect(() => {
    const onFocus = () => void check();
    onFocus();
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [check]);

  if (!permissions) return null;
  return (
    <Card
      title="macOS 시스템 권한"
      hint="켜져 있는데도 미허용이면 예전 버전의 항목입니다. 목록에서 kame-shell을 −로 지우고 +로 다시 추가한 뒤 앱을 다시 시작하세요."
      keywords="전체 디스크 접근 권한 손쉬운 사용 화면 기록 마이크"
      action={
        <button type="button" onClick={() => void check()} className={`${BUTTON} text-xs`}>
          상태 다시 확인
        </button>
      }
    >
      {ROWS.map(({ pane, title, hint, granted }) => (
        <Row key={pane} title={title} hint={hint}>
          <StatusBadge granted={granted(permissions)} />
          <button
            type="button"
            aria-label={`${title} 설정 열기`}
            onClick={() => void attempt(() => openMacosPrivacy(pane))}
            className={`${BUTTON} text-xs`}
          >
            설정 열기
          </button>
        </Row>
      ))}
      {error && (
        <Block>
          <OutcomeText outcome={{ ok: false, message: error }} />
        </Block>
      )}
    </Card>
  );
}

function StatusBadge({ granted }: { granted: boolean | null }) {
  return (
    <span
      role="status"
      className={`shrink-0 rounded-full border px-2 text-xs leading-5 whitespace-nowrap ${
        granted ? "border-emerald-400/30 bg-emerald-400/10 text-emerald-300" : "border-line text-muted"
      }`}
    >
      {granted === null ? "사용할 때 확인" : granted ? "허용됨" : "미허용"}
    </span>
  );
}
