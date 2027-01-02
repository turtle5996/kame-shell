import { expect, test } from "vitest";
import { classifyUtterance, silentContext } from "./directCuRouter";

const base = {
  focus: false, characterName: "카메", liveWakeMode: "name",
  isTaskRunning: false, hasPendingApproval: false,
} as const;

test.each([
  "크롬 켜", "컨트롤 씨", "새 탭", "카메야 탭 열어 줘", "창 닫아", "버튼 눌러", "아래로 스크롤", "한 줄 내려",
  "메모에 적어", "주소 입력해", "복사해 줘", "붙여 넣어", "저장", "뉴스 검색해", "화면 봐", "창 보여줘",
  "카메야, open Safari", "Open https://example.org", "Click OK", "type hello", "Scroll down", "Press Ctrl+S",
  "switch to the next tab", "close window", "check my screen", "Please launch Finder",
])("routes desktop action %s", (goal) => {
  expect(classifyUtterance(goal, base)).toEqual({ kind: "cu", goal });
});

test("focus and control phrases take priority over desktop actions", () => {
  const busy = { ...base, isTaskRunning: true, focus: true };
  const pending = { ...busy, hasPendingApproval: true };
  for (const text of ["컴퓨터 유즈 집중", "집중 모드 켜"]) {
    expect(classifyUtterance(text, base)).toEqual({ kind: "focus", active: true });
  }
  for (const text of ["집중 해제", "집중 모드 꺼"]) {
    expect(classifyUtterance(text, pending)).toEqual({ kind: "focus", active: false });
  }
  for (const text of ["진행해", "승인", "확인", "응 해", "그래."]) {
    expect(classifyUtterance(text, pending)).toEqual({ kind: "approval", decision: "approve" });
  }
  for (const text of ["취소", "거부", "하지 마", "멈춰"]) {
    expect(classifyUtterance(text, pending)).toEqual({ kind: "approval", decision: "reject" });
  }
  for (const text of ["멈춰", "중단", "그만", "스톱"]) {
    expect(classifyUtterance(text, busy)).toEqual({ kind: "abort" });
  }
  expect(classifyUtterance("카메야 안녕", busy).kind).toBe("cu");
  expect(classifyUtterance("승인", base).kind).toBe("ignore");
});

test("requires a name only when configured", () => {
  for (const text of ["카메야 안녕", "안녕 카메님", "카메씨, 뭐 해?", "카메아"]) {
    expect(classifyUtterance(text, base)).toEqual({ kind: "live", text });
  }
  expect(classifyUtterance("별아 안녕", { ...base, characterName: "별" }).kind).toBe("live");
  expect(classifyUtterance("Hey KAME!", { ...base, characterName: "Kame" }).kind).toBe("live");
  expect(classifyUtterance("카메라 어때?", base).kind).toBe("ignore");
  expect(classifyUtterance("오늘 어때?", { ...base, characterName: "" }).kind).toBe("live");
  expect(classifyUtterance("오늘 어때?", { ...base, liveWakeMode: "context" }).kind).toBe("live");
});

test("context includes both the request and result", () => {
  expect(silentContext("창 열어", "성공")).toBe("[컴퓨터 유즈 실행] 요청: 창 열어 / 결과: 성공");
});
