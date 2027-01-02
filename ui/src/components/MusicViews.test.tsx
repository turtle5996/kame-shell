import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { api } from "../api";
import { LiveVoiceContext, type LiveVoice } from "../useLiveVoice";
import type { Project } from "../types";
import type { Transfers } from "../useTransfers";
import { getPreferences, setPreferences } from "../preferences";
import { PlaylistPane } from "./PlaylistView";
import { GoogleView } from "./GoogleView";
import { FloatingMusicPlayer } from "./LiveMusicControls";
import { RightPanel } from "./RightPanel";

vi.mock("./FilePanel", () => ({ FilePanel: () => null }));

const track = { id: "t", playlist_id: "b", title: "노래", channel: null, query: "url", duration_secs: null, position: 0, created_at: "" };
const list = { id: "b", name: "목록 나", tracks: [track], created_at: "", updated_at: "" };
const musicServer = { url: "https://call.test", token: "test" };
const music = {
  trackId: "t", title: "제목", channel: "가수", paused: false, url: "https://example.test/watch",
  playlistId: "b", playlistName: list.name, queueIndex: 0, queueLen: 2,
  queueShuffled: false, queueItems: [{ title: "제목", channel: "가수" }, { title: "두번째" }],
};
let root: Root;
let box: HTMLElement;
let live: LiveVoice;

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  setPreferences({ liveCallServer: "hub", liveMusicAutoplay: false, liveMusicVolume: 0.6 });
  box = document.createElement("div");
  document.body.append(box);
  root = createRoot(box);
  live = {
    status: "live", musicServer, music, playMusic: vi.fn(async () => {}), playPlaylist: vi.fn(), shuffleQueue: vi.fn(), pauseMusic: vi.fn(),
    resumeMusic: vi.fn(), nextMusic: vi.fn(), stopMusic: vi.fn(),
  } as unknown as LiveVoice;
  vi.spyOn(api, "ownNode").mockRejectedValue(new Error());
  vi.spyOn(api, "listMusicPlaylists").mockResolvedValue([{ ...list, id: "a", name: "목록 가" }, list]);
  vi.spyOn(api, "addMusicPlaylistTrack").mockResolvedValue(track);
});

afterEach(() => {
  act(() => root.unmount());
  box.remove();
  localStorage.removeItem("kame.rightPanelOpen");
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const render = (view: ReactNode) => act(async () => {
  root.render(<LiveVoiceContext value={live}>{view}</LiveVoiceContext>);
});
const button = (label: string) => Array.from(box.querySelectorAll("button"))
  .find((b) => b.textContent === label || b.getAttribute("aria-label") === label || b.title === label)!;
const click = (label: string) => act(async () => button(label).click());
const type = (label: string, value: string) => act(async () => {
  const input = box.querySelector<HTMLInputElement>(`[aria-label="${label}"]`)!;
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
  input.dispatchEvent(new Event("input", { bubbles: true }));
});
const panel = <RightPanel project={{} as Project} finderRoot={null} nodes={[]} transfers={{} as Transfers}
  onOpenFile={vi.fn()} onRefreshFiles={vi.fn()} onOpenBrowserUrl={vi.fn()} />;

test("PlaylistView edits tracks on the preferred server outside a call", async () => {
  live = { ...live, status: "idle", musicServer: undefined, music: null };
  vi.mocked(api.listMusicPlaylists).mockResolvedValue([list]);
  vi.spyOn(api, "deleteMusicPlaylistTrack").mockResolvedValue();
  await render(<PlaylistPane />);
  expect(api.listMusicPlaylists).toHaveBeenCalledWith("hub");
  await click("전체 재생");
  expect(live.playPlaylist).toHaveBeenCalledWith("b");
  await click("셔플 재생");
  expect(live.playPlaylist).toHaveBeenCalledWith("b", true);
  await click("노래 재생");
  expect(live.playPlaylist).toHaveBeenCalledWith("b", false, 0);
  await type("바로 재생할 곡", "가수 신곡");
  await click("곡 바로 재생");
  expect(live.playMusic).toHaveBeenCalledWith("가수 신곡");
  await click("노래 삭제");
  expect(api.deleteMusicPlaylistTrack).toHaveBeenCalledWith("b", "t", "hub");
});

test("PlaylistView plays the selected list in order or shuffled", async () => {
  await render(<PlaylistPane />);
  expect(api.listMusicPlaylists).toHaveBeenCalledWith(musicServer);
  const select = box.querySelector("select")!;
  await act(async () => {
    select.value = "b";
    select.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await click("전체 재생");
  await click("셔플 재생");
  expect(live.playPlaylist).toHaveBeenCalledWith("b");
  expect(live.playPlaylist).toHaveBeenCalledWith("b", true);
});

test("RightPanel expands from the music indicator and saves into the chosen list", async () => {
  localStorage.setItem("kame.rightPanelOpen", "0");
  await render(panel);
  expect(button("일시정지")).toBeUndefined();
  await click("제목");
  expect(box.textContent).toContain("목록 나 1/2");
  await click("일시정지");
  await click("다음 곡");
  await click("정지");
  expect(live.pauseMusic).toHaveBeenCalledOnce();
  expect(live.nextMusic).toHaveBeenCalledOnce();
  expect(live.stopMusic).toHaveBeenCalledOnce();
  await click("+ 재생목록");
  expect(api.addMusicPlaylistTrack).not.toHaveBeenCalled();
  await click("목록 가1곡");
  expect(button("목록 나1곡")).toBeUndefined();
  expect(api.addMusicPlaylistTrack).toHaveBeenCalledWith("a", { query: music.url, title: "제목", channel: "가수" }, musicServer);
  expect(box.textContent).toContain("‘목록 가’에 추가했습니다.");
});

test("RightPanel hides idle controls and creates a named list for a standalone track", async () => {
  live = { ...live, music: null };
  await render(panel);
  expect(button("정지")).toBeUndefined();
  live = { ...live, music: { ...music, paused: true, playlistId: null } };
  vi.mocked(api.listMusicPlaylists).mockResolvedValue([]);
  vi.spyOn(api, "createMusicPlaylist").mockResolvedValue(list);
  await render(panel);
  expect(button("다음 곡")).toBeUndefined();
  await click("이어듣기");
  expect(live.resumeMusic).toHaveBeenCalledOnce();
  await click("+ 재생목록");
  expect(api.createMusicPlaylist).not.toHaveBeenCalled();
  await type("새 재생목록 이름", list.name);
  await click("만들고 추가");
  expect(api.createMusicPlaylist).toHaveBeenCalledWith(list.name, musicServer);
  expect(api.addMusicPlaylistTrack).toHaveBeenCalledOnce();
});

test("LiveMusicControls toggles autoplay and sets the volume outside a call", async () => {
  live = { ...live, status: "idle", music: { ...music, playlistId: null } };
  await render(panel);
  expect(button("다음 곡")).toBeUndefined();
  expect(button("자동재생 OFF").getAttribute("aria-pressed")).toBe("false");
  await click("자동재생 OFF");
  expect(getPreferences().liveMusicAutoplay).toBe(true);
  expect(button("자동재생 ON").getAttribute("aria-pressed")).toBe("true");
  await click("다음 곡");
  expect(live.nextMusic).toHaveBeenCalledOnce();
  await type("음악 볼륨", "25");
  expect(getPreferences().liveMusicVolume).toBe(0.25);
});

test("RightPanel can cancel a loading track and shows playback errors", async () => {
  live = { ...live, music: null, musicLoading: true };
  await render(panel);
  await click("정지");
  expect(live.stopMusic).toHaveBeenCalledOnce();
  live = { ...live, musicLoading: false, musicError: "재생 실패" };
  await render(panel);
  expect(box.querySelector('[role="alert"]')?.textContent).toBe("재생 실패");
});

test.each(["loading", "disconnected", "error"])("playlists work when Google is %s", async (state) => {
  const account = vi.spyOn(api, "googleAccount");
  if (state === "error") account.mockRejectedValue(new Error("offline"));
  else if (state === "loading") account.mockReturnValue(new Promise(() => {}));
  else account.mockResolvedValue({ connected: false } as Awaited<ReturnType<typeof api.googleAccount>>);
  await render(<GoogleView online onBack={vi.fn()} onOpenGoogleSettings={vi.fn()} />);
  expect(Array.from(box.querySelectorAll('[role="tab"]'), (tab) => tab.textContent))
    .toEqual(["캘린더", "메일", "드라이브", "재생목록"]);
  await click("재생목록");
  expect(button("전체 재생")).toBeDefined();
  expect(box.querySelectorAll("header")).toHaveLength(1);
});

test("floating controls expand, dismiss the picker and collapse", async () => {
  await render(<FloatingMusicPlayer live={live} />);
  const toggle = box.querySelector("button")!;
  await act(async () => toggle.click());
  await click("+ 재생목록");
  expect(button("목록 나1곡")).toBeDefined();
  await act(async () => { document.body.dispatchEvent(new Event("pointerdown", { bubbles: true })); });
  expect(button("목록 나1곡")).toBeUndefined();
  await click("+ 재생목록");
  await click("+ 재생목록");
  expect(button("목록 나1곡")).toBeUndefined();
  await act(async () => toggle.click());
  expect(button("일시정지")).toBeUndefined();
  expect(api.addMusicPlaylistTrack).not.toHaveBeenCalled();
});
