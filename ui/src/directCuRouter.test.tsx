import { expect, test } from "vitest";
import { classifyUtterance, silentContext } from "./directCuRouter";

const base = {
  focus: false, characterName: "카메", liveWakeMode: "name",
  isTaskRunning: false, hasPendingApproval: false,
} as const;

test.each([
  "크롬 켜", "컨트롤 씨", "새 탭", "카메야 탭 열어 줘", "창 닫아", "버튼 눌러", "아래로 스크롤", "한 줄 내려",
  "메모에 적어", "메모장에 테스트라고 써줘", "주소 입력해", "복사해 줘", "붙여 넣어", "저장", "뉴스 검색해", "화면 봐", "창 보여줘",
  "일단은 지금 화면을 이어가기 눌러주고 일단 그다음에", "이어하기 버튼 눌러주고 일단", "유튜브 켜고 노래 틀어줘",
  "검색하고 일단", "새 탭 열고 일단", "창 닫고 일단",
  "페이지 마지막까지 내려줘", "이미지 마우스로 클릭해줘", "메시지 마지막 거 눌러줘", "필요 없는 탭 닫아줘", "저장 안 해도 되니까 닫아줘",
  "카메야, open Safari", "Open https://example.org", "Click OK", "type hello", "Scroll down", "Press Ctrl+S",
  "switch to the next tab", "close window", "check my screen", "Please launch Finder",
])("routes desktop action %s", (goal) => {
  expect(classifyUtterance(goal, base)).toEqual({ kind: "cu", goal });
});

test("focus and control phrases take priority over desktop actions", () => {
  const busy = { ...base, isTaskRunning: true, focus: true };
  const pending = { ...busy, hasPendingApproval: true };
  for (const text of ["컴퓨터 유즈 꺼줘", "카메야 컴퓨터 유즈 꺼줘", "컴퓨터 유지 꺼줘", "음성 조작 종료", "직통 모드 꺼"]) {
    expect(classifyUtterance(text, pending)).toEqual({ kind: "direct_cu", active: false });
  }
  for (const text of ["컴퓨터 유즈 시작해줘", "카메야 컴퓨터 유즈 시작해줘", "컴퓨터 유지 시작 좀 해줘", "음성 조작 켜줘"]) {
    expect(classifyUtterance(text, base)).toEqual({ kind: "direct_cu", active: true });
  }
  for (const text of ["컴퓨터 유즈 집중", "컴퓨터 유즈 집중 켜줘", "컴퓨터 유즈 집중 모드 켜줘", "카메야 집중 모드 켜"]) {
    expect(classifyUtterance(text, base)).toEqual({ kind: "focus", active: true });
  }
  for (const text of ["집중 해제", "집중 모드 꺼", "컴퓨터 유즈 집중 모드 꺼줘"]) {
    expect(classifyUtterance(text, pending)).toEqual({ kind: "focus", active: false });
  }
  for (const text of ["진행해", "승인", "확인", "응 해", "그래."]) {
    expect(classifyUtterance(text, pending)).toEqual({ kind: "approval", decision: "approve" });
  }
  for (const text of ["취소", "거부", "하지 마", "멈춰"]) {
    expect(classifyUtterance(text, pending)).toEqual({ kind: "approval", decision: "reject" });
  }
  for (const text of ["멈춰", "카메야 멈춰", "중단", "그만", "스톱"]) {
    expect(classifyUtterance(text, busy)).toEqual({ kind: "abort" });
  }
  expect(classifyUtterance("카메야", base)).toEqual({ kind: "live", text: "카메야" });
  expect(classifyUtterance("카메야 안녕", busy).kind).toBe("cu");
  expect(classifyUtterance("승인", base).kind).toBe("ignore");
  for (const chatter of [
    "이거 내꺼야",
    "아틀리에 사이클 재밌네",
    "벌써?",
    "커피가 써요",
    "나 요즘 아이폰 써",
    "적어도 세 개는 필요해",
    "창문 열어 놨어?",
    "누르지 마",
    "열어보지 마",
    "불 끄고 잤어",
    "문 닫고 나왔어",
    "가계부 적고 있어",
    "돈을 너무 써서 걱정이야",
    "비가 내려서 못 갔어",
    "불 끄고 바로 잤어",
    "문 닫고 나서 나왔어",
    "저장하고 닫지 말아주세요",
  ]) {
    expect(classifyUtterance(chatter, base), chatter).toEqual({ kind: "ignore" });
  }
  expect(classifyUtterance("카메야 최소화가 무슨 뜻이야?", base)).toEqual({
    kind: "live",
    text: "카메야 최소화가 무슨 뜻이야?",
  });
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
