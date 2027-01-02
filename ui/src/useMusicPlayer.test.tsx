import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

const { player, options } = vi.hoisted(() => ({
  player: {
    play: vi.fn(), pause: vi.fn(), resume: vi.fn(), stop: vi.fn(), setVolume: vi.fn(),
    setSpeaker: vi.fn(), setDucked: vi.fn(), close: vi.fn(),
  },
  options: { current: undefined as undefined | { onEnded(id: string): void; onError(message: string): void } },
}));
vi.mock("./musicPlayer", async (original) => ({
  ...(await original<typeof import("./musicPlayer")>()),
  createMusicPlayer: vi.fn((value) => { options.current = value; return player; }),
}));

import * as apiModule from "./api";
import { createMusicPlayer } from "./musicPlayer";
import { getPreferences, setPreferences } from "./preferences";
import { useLiveVoice, type LiveVoice } from "./useLiveVoice";
import { useMusicPlayer } from "./useMusicPlayer";

const { api } = apiModule;
const server = { url: "https://music.test", token: "secret" };
const resolved = (query: string) => ({ track_id: `id-${query}`, title: query, channel: "가수", url: `https://yt.test/${query}` });
const entry = (query: string) => ({
  id: query, playlist_id: "p", title: query, channel: null, query, duration_secs: null, position: 0, created_at: "",
});
let root: Root;
let hook: ReturnType<typeof useMusicPlayer>;

function Probe() {
  hook = useMusicPlayer();
  return null;
}

beforeEach(async () => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.clearAllMocks();
  setPreferences({ liveMusicAutoplay: false, liveMusicVolume: 0.6 });
  vi.spyOn(apiModule, "musicConnection").mockResolvedValue(server);
  vi.spyOn(api, "resolveMusicTrack").mockImplementation(async (query) => resolved(query));
  vi.spyOn(api, "recommendNextMusicTrack").mockResolvedValue(resolved("추천"));
  vi.spyOn(api, "listMusicPlaylists").mockResolvedValue([
    { id: "p", name: "목록", tracks: [entry("a"), entry("b")], created_at: "", updated_at: "" },
  ]);
  setPreferences({ liveCallServer: "auto" });
  root = createRoot(document.createElement("div"));
  await act(async () => root.render(<Probe />));
});
afterEach(() => {
  act(() => root.unmount());
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const run = (action: () => unknown) => act(async () => { await action(); });
const end = () => run(() => options.current!.onEnded(hook.playback.music!.trackId));
function connect() {
  const send = vi.fn(() => true);
  hook.controller.setServer(server);
  hook.controller.connect(send);
  return send;
}

test("plays a single track outside a call and stops at its end without autoplay", async () => {
  await run(() => hook.playback.playMusic("노래"));
  expect(hook.playback.music).toMatchObject({ title: "노래", playlistId: null, paused: false });
  const url = new URL(player.play.mock.calls[0]![0] as string);
  expect(url.origin).toBe(server.url);
  expect(url.searchParams.get("token")).toBe("secret");
  await run(hook.playback.pauseMusic);
  expect(hook.playback.music?.paused).toBe(true);
  await run(hook.playback.resumeMusic);
  await act(async () => setPreferences({ liveMusicVolume: 0.2 }));
  expect(player.setVolume).toHaveBeenLastCalledWith(0.2);
  await end();
  expect(hook.playback.music).toBeNull();
  expect(api.recommendNextMusicTrack).not.toHaveBeenCalled();
});

test("plays a playlist in order, then recommended tracks on end and on next", async () => {
  setPreferences({ liveMusicAutoplay: true });
  await run(() => hook.playback.playPlaylist("p"));
  expect(hook.playback.music).toMatchObject({ title: "a", playlistName: "목록", queueIndex: 0, queueLen: 2 });
  await end();
  expect(hook.playback.music).toMatchObject({ title: "b", queueIndex: 1 });
  // Looked for while the song before it plays, and then asked for again.
  expect(vi.mocked(api.resolveMusicTrack).mock.calls).toEqual([["a", server], ["b", server, true], ["b", server]]);
  const wanted = {
    url: "https://yt.test/b", title: "b", channel: "가수", exclude_urls: ["https://yt.test/a", "https://yt.test/b"],
  };
  expect(vi.mocked(api.recommendNextMusicTrack).mock.calls).toEqual([[{ ...wanted, prepare: true }, server]]);
  await end();
  expect(api.recommendNextMusicTrack).toHaveBeenCalledWith(wanted, server);
  expect(hook.playback.music).toMatchObject({ title: "추천", playlistId: null });
  await run(hook.playback.nextMusic);
  // Each song that plays has the next one prepared.
  expect(api.recommendNextMusicTrack).toHaveBeenCalledTimes(5);
});

test("shuffles a playlist outside a call", async () => {
  vi.spyOn(Math, "random").mockReturnValue(0);
  await run(() => hook.playback.playPlaylist("p", true));
  expect(hook.playback.music?.title).toBe("b");
});

test("ignores a lookup that was stopped or replaced, and reports a failed one", async () => {
  const answers: ((track: ReturnType<typeof resolved>) => void)[] = [];
  vi.mocked(api.resolveMusicTrack).mockImplementation(() => new Promise((resolve) => answers.push(resolve)));
  await run(() => { void hook.playback.playMusic("old"); });
  expect(hook.playback.musicLoading).toBe(true);
  await run(hook.playback.stopMusic);
  expect(hook.playback.musicLoading).toBe(false);
  await run(() => { void hook.playback.playMusic("new"); });
  await run(() => answers[0]!(resolved("old")));
  expect(player.play).not.toHaveBeenCalled();
  await run(() => answers[1]!(resolved("new")));
  expect(hook.playback.music?.title).toBe("new");
  vi.mocked(api.resolveMusicTrack).mockRejectedValue(new Error("찾지 못함"));
  await run(() => hook.playback.playMusic("x"));
  expect(hook.playback).toMatchObject({ music: null, musicLoading: false, musicError: "찾지 못함" });
});

test("syncs autoplay with the call and delegates live playback", async () => {
  let send!: ReturnType<typeof connect>;
  await run(() => { send = connect(); });
  expect(send).toHaveBeenLastCalledWith({ action: "autoplay", autoplay: false });
  await act(async () => setPreferences({ liveMusicAutoplay: true }));
  expect(send).toHaveBeenLastCalledWith({ action: "autoplay", autoplay: true });
  await run(() => hook.controller.receive({ type: "music", action: "autoplay", autoplay: false }, server));
  expect(getPreferences().liveMusicAutoplay).toBe(false);
  await run(() => hook.playback.playPlaylist("p", true));
  expect(send).toHaveBeenLastCalledWith({ action: "play_playlist", playlist_id: "p", shuffle: true });
  expect(api.listMusicPlaylists).not.toHaveBeenCalled();
  await run(() => hook.controller.receive({ type: "music", action: "play", track_id: "live", title: "라이브" }, server));
  await run(hook.playback.nextMusic);
  expect(send).toHaveBeenLastCalledWith({ action: "next" });
  await end();
  expect(send).toHaveBeenLastCalledWith({ action: "ended", track_id: "live" });
});

test("the echo of replacing live music does not stop the new track", async () => {
  await run(connect);
  await run(() => hook.controller.receive({ type: "music", action: "play", track_id: "live", title: "라이브" }, server));
  await run(() => hook.playback.playMusic("내 곡"));
  await run(() => hook.controller.receive({ type: "music", action: "stop" }, server));
  expect(hook.playback.music?.title).toBe("내 곡");
  await run(() => hook.controller.receive({ type: "music", action: "stop" }, server));
  expect(hook.playback.music).toBeNull();
});

test("live music outlives its call and is no longer ducked", async () => {
  await run(connect);
  await run(() => hook.controller.receive(
    { type: "music", action: "play", track_id: "live", title: "라이브", playlist_id: "p" }, server));
  player.stop.mockClear();
  await run(hook.controller.disconnect);
  expect(player.stop).not.toHaveBeenCalled();
  expect(player.setDucked).toHaveBeenLastCalledWith(false);
  expect(hook.playback.music).toMatchObject({ title: "라이브", playlistId: null });
  await end();
  expect(hook.playback.music).toBeNull();
});

test("starting and ending a call keeps standalone music playing", async () => {
  vi.stubGlobal("AudioContext", class {
    state = "running";
    currentTime = 0;
    destination = {};
    createGain = () => ({ connect: vi.fn(), disconnect: vi.fn(), gain: { value: 1 } });
    createAnalyser = () => ({ connect: vi.fn(), disconnect: vi.fn(), fftSize: 256 });
    close = async () => {};
  });
  vi.stubGlobal("navigator", { mediaDevices: { getUserMedia: () => new Promise(() => {}) } });
  let live!: LiveVoice;
  function LiveProbe() {
    live = useLiveVoice();
    return null;
  }
  await act(async () => root.render(<LiveProbe />));
  vi.mocked(createMusicPlayer).mockClear();
  await run(() => live.playMusic("노래"));
  player.stop.mockClear();
  await run(() => live.start("gemini_live"));
  expect(live.status).toBe("connecting");
  await run(() => live.stop());
  expect(live.status).toBe("idle");
  expect(live.music?.title).toBe("노래");
  expect(player.stop).not.toHaveBeenCalled();
  expect(createMusicPlayer).toHaveBeenCalledOnce();
});
