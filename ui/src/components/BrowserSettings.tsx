import type { Browser } from "../useBrowser";
import { BUTTON, Card, Guide, Row } from "./SettingsParts";

export function BrowserSettings({ browser, online }: { browser: Browser; online: boolean }) {
  const { state, busy, error, close } = browser;
  return (
    <>
      <Card title="AI 브라우저" keywords="cdp chromium 상태 닫기" hint="AI가 웹 페이지를 열고 시험할 때 쓰는 화면 없는 Chromium입니다.">
        <Row
          title={
            <span className="flex items-center gap-2">
              <span className={`size-2 shrink-0 rounded-full ${state.active && online ? "bg-shell" : "bg-muted/50"}`} />
              {!online ? "연결되지 않음" : state.active ? "실행 중" : "꺼져 있음"}
            </span>
          }
          hint={state.active ? "사용하지 않으면 저절로 종료됩니다." : "AI가 페이지를 열면 시작됩니다."}
        >
          <button type="button" disabled={!online || !state.active || busy} onClick={() => void close()} className={BUTTON}>
            {busy ? "처리 중…" : "브라우저 닫기"}
          </button>
        </Row>
        {state.active && (
          <Row
            title={state.title || "제목 없는 페이지"}
            hint={<span className="selectable font-mono break-all">{state.url}</span>}
          >
            <span className={`shrink-0 text-xs tabular-nums ${state.error_count > 0 ? "text-danger" : "text-muted"}`}>
              콘솔 오류 {state.error_count}개
            </span>
          </Row>
        )}
        {error && (
          <p role="alert" className="selectable px-4 py-3 text-xs break-words text-danger">
            {error}
          </p>
        )}
      </Card>
      <Card title="kame browser" keywords="터미널 명령 cli 가이드" hint="터미널이나 AI CLI에서 웹 앱을 시험하는 명령입니다.">
        <Guide
          commands={[
            ["kame browser open localhost:3000", "페이지 열기"],
            ["kame browser screenshot", "화면을 PNG로 저장"],
            ["kame browser click 'button[type=submit]'", "요소 클릭"],
            ["kame browser type 'input[name=q]' 검색어", "글자 입력"],
            ["kame browser eval 'document.title'", "JavaScript 실행"],
            ["kame browser console", "콘솔 메시지와 오류"],
            ["kame browser close", "브라우저 종료"],
          ]}
        />
      </Card>
    </>
  );
}
