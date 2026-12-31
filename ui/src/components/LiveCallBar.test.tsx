import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { LiveVoice } from "../useLiveVoice";

const { invokeMock, isTauriMock } = vi.hoisted(() => ({
  invokeMock: vi.fn(() => Promise.resolve()),
  isTauriMock: vi.fn(() => true),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: invokeMock,
  isTauri: isTauriMock,
}));

import { LiveCallBar } from "./LiveCallBar";

function makeLive(more: Partial<LiveVoice> = {}): LiveVoice {
  return {
    status: "live",
    active: true,
    reconnecting: false,
    backend: "gemini_live",
    muted: false,
    transcript: [
      { role: "user", text: "우리 보관함 있잖아, 그거 따로 저장되는 건가?" },
      { role: "assistant", text: "라이브 박스 파일은 시스템의 지정된 별도 공간에 안전하게 저장됩니다." },
    ],
    log: [{ kind: "transcript", role: "user", text: "테스트 내역" }],
    toolStatus: "⚡ 서버에 요청 중…",
    error: "",
    expression: { name: "neutral", seq: 0 },
    screenSharing: false,
    noteRecording: true,
    noteTarget: "kame-shell",
    unreadFiles: 3,
    latestFile: null,
    level: () => 0.2,
    levels: () => ({ mic: 0.2, ai: 0.1 }),
    start: vi.fn(),
    stop: vi.fn(),
    toggleMute: vi.fn(),
    sendText: vi.fn(() => true),
    sendInteraction: vi.fn(),
    stopScreenShare: vi.fn(),
    clearUnreadFiles: vi.fn(),
    sendLiveFile: vi.fn(() => true),
    ...more,
  };
}

let root: Root;
let box: HTMLElement;

beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
  isTauriMock.mockReturnValue(true);
  box = document.createElement("div");
  document.body.appendChild(box);
  root = createRoot(box);
});

afterEach(async () => {
  await act(async () => root.unmount());
  box.remove();
});

test("expanded bar separates wrapping controls from status/transcript strip so badges and buttons cannot overflow", async () => {
  const onOpenFiles = vi.fn();
  await act(async () => {
    root.render(<LiveCallBar live={makeLive()} onOpenFiles={onOpenFiles} />);
  });

  const bar = box.querySelector('section[aria-label="라이브 통화"]');
  expect(bar).not.toBeNull();
  expect(bar?.className).toContain("flex-col");

  const controls = bar?.querySelector("[data-live-bar-controls]");
  const status = bar?.querySelector("[data-live-bar-status]");
  expect(controls).not.toBeNull();
  expect(status).not.toBeNull();
  expect(controls?.className).toContain("flex-wrap");
  expect(status?.className).toContain("flex-wrap");

  // All interactive controls stay in the controls row, including 보관함 and 접기.
  expect(controls?.querySelector('button[aria-label="볼륨 조절"]')).not.toBeNull();
  expect(controls?.textContent).toContain("내역");
  expect(controls?.textContent).toContain("보관함");
  expect(controls?.textContent).toContain("3");
  expect(controls?.querySelector('button[aria-label="음소거"]')).not.toBeNull();
  expect(controls?.textContent).toContain("통화 종료");
  expect(controls?.querySelector('button[aria-label="화면 위로 띄우기"]')).not.toBeNull();
  expect(controls?.querySelector('button[aria-label="라이브 통화 접기"]')).not.toBeNull();

  // Dynamic transcript, note recording badge, and tool status stay in the status strip.
  expect(status?.textContent).toContain("우리 보관함 있잖아");
  expect(status?.textContent).toContain("MD 기록 중");
  expect(status?.textContent).toContain("⚡ 서버에 요청 중…");
});

test("collapsing and expanding switches cleanly and keeps controls accessible", async () => {
  await act(async () => {
    root.render(<LiveCallBar live={makeLive()} onOpenFiles={vi.fn()} />);
  });

  const collapseBtn = box.querySelector('button[aria-label="라이브 통화 접기"]') as HTMLButtonElement;
  await act(async () => {
    collapseBtn.click();
  });

  expect(box.querySelector("[data-live-bar-controls]")).toBeNull();
  const expandBtn = box.querySelector('button[aria-label="라이브 통화 펼치기"]') as HTMLButtonElement;
  expect(expandBtn).not.toBeNull();

  await act(async () => {
    expandBtn.click();
  });
  expect(box.querySelector("[data-live-bar-controls]")).not.toBeNull();
});

test("error state renders readable alert in status strip with retry and close controls", async () => {
  const live = makeLive({
    status: "error",
    active: false,
    error: "연결이 끊어졌습니다. 네트워크 상태를 확인해 주세요.",
    toolStatus: "",
    noteRecording: false,
  });
  await act(async () => {
    root.render(<LiveCallBar live={live} onOpenFiles={vi.fn()} />);
  });

  const controls = box.querySelector("[data-live-bar-controls]");
  const status = box.querySelector("[data-live-bar-status]");
  expect(controls?.textContent).toContain("다시 걸기");
  expect(controls?.textContent).toContain("닫기");
  expect(status?.querySelector('[role="alert"]')?.textContent).toContain("연결이 끊어졌습니다");
});
