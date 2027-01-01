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
    music: null,
    musicServer: undefined,
    pauseMusic: vi.fn(),
    resumeMusic: vi.fn(),
    stopMusic: vi.fn(),
    nextMusic: vi.fn(),
    playPlaylist: vi.fn(),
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

const clickText = (text: string) => {
  const button = Array.from(box.querySelectorAll("button")).find((item) => item.textContent === text);
  if (!button) throw new Error(`Missing button ${text}`);
  return act(async () => button.click());
};

async function openVolume(live: LiveVoice) {
  await act(async () => root.render(<LiveCallBar live={live} />));
  await act(async () => box.querySelector<HTMLButtonElement>('button[aria-label="볼륨 조절"]')!.click());
}

test("music volume and all ducking modes persist and reflect external changes", async () => {
  const { getPreferences, setPreferences } = await import("../preferences");
  setPreferences({ liveMusicVolume: 0.6, liveMusicDucking: "smart" });
  await openVolume(makeLive());
  expect(box.querySelectorAll('input[type="range"]')).toHaveLength(3);
  const input = box.querySelector<HTMLInputElement>('[aria-label="음악 볼륨"]')!;
  expect(input.value).toBe("60");
  expect(input.max).toBe("100");
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "37");
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
  expect(getPreferences().liveMusicVolume).toBe(0.37);
  for (const [label, mode] of [["AI만", "ai_only"], ["끄기", "off"], ["스마트", "smart"]]) {
    await clickText(label!);
    expect(getPreferences().liveMusicDucking).toBe(mode);
    expect(box.querySelector('[aria-label="덕킹 모드"] [aria-pressed="true"]')?.textContent).toBe(label);
    expect(JSON.parse(localStorage.getItem("kame.preferences")!).liveMusicDucking).toBe(mode);
  }
  await act(async () => setPreferences({ liveMusicVolume: 1.5 }));
  expect(input.value).toBe("100");
  await act(async () => setPreferences({ liveMusicVolume: -1 }));
  expect(input.value).toBe("0");
});

test("now playing sends controls and saves the URL to the selected live playlist", async () => {
  const { api } = await import("../api");
  const metadata = { created_at: "", updated_at: "", tracks: [] };
  const track = { id: "t", playlist_id: "b", title: "노래", channel: null, query: "url", duration_secs: null, position: 0, created_at: "" };
  const playlists = vi.spyOn(api, "listMusicPlaylists").mockResolvedValue([
    { ...metadata, id: "a", name: "목록 가" }, { ...metadata, id: "b", name: "목록 나", tracks: [track] },
  ]);
  const save = vi.spyOn(api, "addMusicPlaylistTrack").mockResolvedValue(track);
  const musicServer = { url: "https://call.test", token: "test" };
  const live = makeLive({
    musicServer,
    music: {
      trackId: "t", title: "제목", channel: "가수", paused: false, url: "https://example.test/watch",
      playlistId: "a", playlistName: "목록 가", queueIndex: 0, queueLen: 2,
    },
  });
  await openVolume(live);
  expect(box.textContent).toContain("제목");
  expect(box.textContent).toContain("목록 가");
  await clickText("일시정지");
  await clickText("다음 곡");
  await clickText("정지");
  expect(live.pauseMusic).toHaveBeenCalledOnce();
  expect(live.nextMusic).toHaveBeenCalledOnce();
  expect(live.stopMusic).toHaveBeenCalledOnce();
  await clickText("재생목록");
  expect(playlists).toHaveBeenCalledWith(musicServer);
  const select = box.querySelector("select")!;
  await act(async () => {
    select.value = "b";
    select.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await clickText("셔플 재생");
  expect(live.playPlaylist).toHaveBeenCalledWith("b", true);
  await clickText("+ 재생목록");
  expect(save).toHaveBeenCalledWith("b", { query: live.music!.url, title: "제목", channel: "가수" }, musicServer);
  vi.restoreAllMocks();
});
