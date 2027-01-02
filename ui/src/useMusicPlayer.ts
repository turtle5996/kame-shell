import { useEffect, useMemo, useState } from "react";
import { api, musicConnection, type MusicServer } from "./api";
import type { LiveEvent } from "./liveAudio";
import { createMusicPlayer } from "./musicPlayer";
import { getPreferences, setPreferences, usePreferences } from "./preferences";
import type { MusicPlaylistTrack, ResolvedMusicTrack } from "./types";

interface QueueEntry {
  title: string;
  channel?: string | null;
}

interface LiveMusicState {
  trackId: string;
  title: string;
  channel: string | null;
  url: string | null;
  durationSecs?: number | null;
  paused: boolean;
  playlistId: string | null;
  playlistName: string | null;
  queueIndex: number | null;
  queueLen: number | null;
  queueShuffled: boolean;
  queueItems: QueueEntry[];
}

type MusicCommand =
  | { action: "autoplay"; autoplay: boolean }
  | { action: "pause" | "resume" | "stop" | "next" | "shuffle_queue" }
  | { action: "play_playlist"; playlist_id: string; shuffle: boolean; start_index?: number }
  | { action: "ended"; track_id: string };

type Queue = {
  playlistId: string;
  playlistName: string;
  tracks: MusicPlaylistTrack[];
  index: number;
  shuffle: boolean;
};
type MusicEvent = Extract<LiveEvent, { type: "music" }>;

function createController(
  setMusic: (value: LiveMusicState | null) => void,
  setPosition: (value: number) => void,
  setServer: (value?: MusicServer) => void,
  setLoading: (value: boolean) => void,
  setError: (message: string) => void,
) {
  let player: ReturnType<typeof createMusicPlayer> | undefined;
  let send: ((command: MusicCommand) => boolean) | undefined;
  let callServer: MusicServer | undefined;
  let current: LiveMusicState | null = null;
  let source: "live" | "standalone" = "standalone";
  let server: MusicServer;
  let queue: Queue | undefined;
  let history: string[] = [];
  let request = 0;
  let seekOffset = 0;
  let lastTrack: ResolvedMusicTrack | undefined;
  /** Stops the server has yet to echo. What it says about playback until then is outdated. */
  let pendingStops = 0;

  function stopServer() {
    if (send?.({ action: "stop" })) pendingStops++;
  }

  function show(value: LiveMusicState | null) {
    current = value;
    setMusic(value);
  }

  function reset(message = "") {
    request++;
    player?.stop();
    queue = undefined;
    source = "standalone";
    seekOffset = 0;
    lastTrack = undefined;
    setPosition(0);
    show(null);
    setLoading(false);
    setError(message);
  }

  /** Keeps a track of a call playing once its server no longer knows about it. */
  function detach() {
    pendingStops = 0;
    if (source !== "live") return;
    source = "standalone";
    if (current) {
      show({
        ...current,
        playlistId: null,
        playlistName: null,
        queueIndex: null,
        queueLen: null,
        queueShuffled: false,
        queueItems: [],
      });
    }
  }

  // Create the audio context in a user gesture and keep it until provider teardown.
  function prepare() {
    const prefs = getPreferences();
    player ??= createMusicPlayer({
      speakerDeviceId: prefs.speakerDeviceId,
      volume: prefs.liveMusicVolume,
      onError: reset,
      onProgress(elapsed, trackId) {
        if (current?.trackId !== trackId) return;
        setPosition(seekOffset + elapsed);
      },
      onEnded(trackId) {
        if (current?.trackId !== trackId) return;
        if (source === "live" && send?.({ action: "ended", track_id: trackId })) {
          show(null);
          return;
        }
        nextMusic();
      },
    });
    return player;
  }

  function play(track: ResolvedMusicTrack, target: MusicServer, event?: MusicEvent, startSecs = 0) {
    server = target;
    lastTrack = track;
    source = event ? "live" : "standalone";
    seekOffset = Math.max(0, startSecs);
    const url = new URL(`${server.url}/api/v1/voice/live/music/${encodeURIComponent(track.track_id)}/stream`);
    if (server.token) url.searchParams.set("token", server.token);
    url.searchParams.set("format", "pcm");
    if (seekOffset > 0) url.searchParams.set("start", seekOffset.toFixed(2));
    if (track.url && seekOffset === 0) history = [...history, track.url].slice(-30);
    setPosition(seekOffset);
    show({
      trackId: track.track_id, title: track.title, channel: track.channel ?? null, url: track.url ?? null,
      durationSecs: track.duration_secs ?? current?.durationSecs ?? null,
      paused: false, playlistId: event?.playlist_id ?? queue?.playlistId ?? null,
      playlistName: event?.playlist_name ?? queue?.playlistName ?? null,
      queueIndex: event?.queue_index ?? queue?.index ?? null,
      queueLen: event?.queue_len ?? queue?.tracks.length ?? null,
      queueShuffled: event?.queue_shuffled ?? queue?.shuffle ?? false,
      queueItems: event?.queue_items
        ?? queue?.tracks.map((item) => ({ title: item.title, channel: item.channel ?? null }))
        ?? [],
    });
    prepare().play(url.toString(), track.track_id, track.title);
  }

  function seekMusic(seconds: number) {
    if (!current || !lastTrack || !server || !Number.isFinite(seconds)) return;
    const max = current.durationSecs != null && current.durationSecs > 0
      ? Math.max(0, current.durationSecs - 0.5)
      : seconds;
    const target = Math.max(0, Math.min(seconds, max));
    const wasPaused = current.paused;
    seekOffset = target;
    setPosition(target);
    const url = new URL(`${server.url}/api/v1/voice/live/music/${encodeURIComponent(lastTrack.track_id)}/stream`);
    if (server.token) url.searchParams.set("token", server.token);
    url.searchParams.set("format", "pcm");
    if (target > 0) url.searchParams.set("start", target.toFixed(2));
    const p = prepare();
    p.play(url.toString(), lastTrack.track_id, lastTrack.title);
    if (wasPaused) p.pause();
    show({ ...current, paused: wasPaused });
  }

  async function load(
    resolve: (target: MusicServer, id: number) => Promise<ResolvedMusicTrack | undefined>,
    target?: MusicServer,
    pendingQueue?: Queue,
  ) {
    stopServer();
    reset();
    const id = request;
    setLoading(true);
    try {
      prepare();
      const connection = target ?? callServer ?? await musicConnection(getPreferences().liveCallServer);
      if (id !== request) return;
      const track = await resolve(connection, id);
      if (id !== request || !track) return;
      if (pendingQueue) queue = pendingQueue;
      play(track, connection);
      prepareNext();
    } catch (error) {
      if (id === request) reset(error instanceof Error ? error.message : "음악을 재생하지 못했습니다.");
    } finally {
      if (id === request) setLoading(false);
    }
  }

  function recommendation({ url, title, channel }: LiveMusicState) {
    return { url: url ?? undefined, title, channel: channel ?? undefined, exclude_urls: history };
  }

  /**
   * Has the server look for the next song while this one plays, so that it can
   * start at once. During a call the server does so by itself.
   */
  function prepareNext() {
    if (source === "live" || !current) return;
    const next = queue?.tracks[queue.index + 1];
    const found = next
      ? api.resolveMusicTrack(next.query, server, true)
      : getPreferences().liveMusicAutoplay &&
        api.recommendNextMusicTrack({ ...recommendation(current), prepare: true }, server);
    // It is looked for again when it is its turn.
    if (found) found.catch(() => {});
  }

  function nextMusic() {
    if (source === "live" && send?.({ action: "next" })) return;
    const index = (queue?.index ?? -1) + 1;
    const next = queue?.tracks[index];
    if (queue && next) {
      void load((target) => api.resolveMusicTrack(next.query, target), server, { ...queue, index });
    } else if (current && getPreferences().liveMusicAutoplay) {
      const wanted = recommendation(current);
      void load((target) => api.recommendNextMusicTrack(wanted, target), server);
    } else reset();
  }

  function playPlaylist(playlistId: string, shuffle = false, startIndex = 0) {
    if (send?.({
      action: "play_playlist",
      playlist_id: playlistId,
      shuffle,
      ...(shuffle ? {} : { start_index: startIndex }),
    })) {
      request++;
      setLoading(false);
      setError("");
      return;
    }
    void load(async (target, id) => {
      const lists = await api.listMusicPlaylists(target);
      if (request !== id) return;
      const list = lists.find((item) => item.id === playlistId);
      if (!list?.tracks.length) throw new Error("재생할 곡이 없습니다.");
      const tracks = [...list.tracks];
      let index = 0;
      if (shuffle) {
        for (let i = tracks.length - 1; i > 0; i--) {
          const j = Math.floor(Math.random() * (i + 1));
          [tracks[i], tracks[j]] = [tracks[j]!, tracks[i]!];
        }
      } else {
        index = Math.max(0, Math.min(startIndex, tracks.length - 1));
      }
      queue = { playlistId, playlistName: list.name, tracks, index, shuffle };
      return api.resolveMusicTrack(tracks[index]!.query, target);
    });
  }

  function shuffleQueue() {
    if (source === "live" && send?.({ action: "shuffle_queue" })) return;
    if (!queue || !current) return;
    const rest = queue.tracks.slice(queue.index + 1);
    if (rest.length <= 1) return;
    for (let i = rest.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [rest[i], rest[j]] = [rest[j]!, rest[i]!];
    }
    queue = { ...queue, tracks: [...queue.tracks.slice(0, queue.index + 1), ...rest], shuffle: true };
    show({
      ...current,
      queueIndex: queue.index,
      queueLen: queue.tracks.length,
      queueShuffled: true,
      queueItems: queue.tracks.map((item) => ({ title: item.title, channel: item.channel ?? null })),
    });
    prepareNext();
  }

  function control(action: "pause" | "resume" | "stop", remote = false) {
    if (action === "stop") {
      if (!remote) stopServer();
      return reset();
    }
    if (!remote && source === "live") send?.({ action });
    player?.[action]();
    if (current) show({ ...current, paused: action === "pause" });
  }

  return {
    controls: {
      playMusic: (query: string) => load((target) => api.resolveMusicTrack(query, target)),
      playPlaylist, shuffleQueue, nextMusic, seekMusic,
      stopMusic: () => control("stop"),
      pauseMusic: () => control("pause"),
      resumeMusic: () => control("resume"),
    },
    prepare,
    setDucked: (value: boolean) => player?.setDucked(value),
    setVolume: (value: number) => player?.setVolume(value),
    setSpeaker: (id: string) => player?.setSpeaker(id),
    setAutoplay: (autoplay: boolean) => send?.({ action: "autoplay", autoplay }),
    setServer(target: MusicServer) {
      callServer = target;
      setServer(target);
    },
    connect(sender: typeof send) {
      // Each connection has a new player on the server.
      detach();
      send = sender;
      send?.({ action: "autoplay", autoplay: getPreferences().liveMusicAutoplay });
    },
    disconnect() {
      player?.setDucked(false);
      send = undefined;
      callServer = undefined;
      setServer(undefined);
      detach();
    },
    receive(event: MusicEvent, target: MusicServer) {
      if (pendingStops && event.action !== "volume" && event.action !== "autoplay") {
        if (event.action === "stop") pendingStops--;
        return;
      }
      if (event.action === "play" && event.track_id) {
        reset();
        play({ ...event, track_id: event.track_id, title: event.title || "음악" }, target, event);
      } else if (event.action === "volume" && typeof event.volume === "number") {
        setPreferences({ liveMusicVolume: event.volume });
      } else if (event.action === "autoplay" && typeof event.autoplay === "boolean") {
        setPreferences({ liveMusicAutoplay: event.autoplay });
      } else if (event.action === "queue" && current && event.queue_items) {
        show({
          ...current,
          playlistId: event.playlist_id ?? current.playlistId,
          playlistName: event.playlist_name ?? current.playlistName,
          queueIndex: event.queue_index ?? current.queueIndex,
          queueLen: event.queue_len ?? event.queue_items.length,
          queueShuffled: event.queue_shuffled ?? current.queueShuffled,
          queueItems: event.queue_items,
        });
      } else if (event.action === "pause" || event.action === "resume" || event.action === "stop") {
        control(event.action, true);
      }
    },
    close() {
      request++;
      player?.close();
      player = undefined;
    },
  };
}

export function useMusicPlayer() {
  const [music, setMusic] = useState<LiveMusicState | null>(null);
  const [musicPosition, setPosition] = useState(0);
  const [musicServer, setServer] = useState<MusicServer>();
  const [musicLoading, setLoading] = useState(false);
  const [musicError, setError] = useState("");
  const [controller] = useState(() => createController(setMusic, setPosition, setServer, setLoading, setError));
  const { liveMusicAutoplay, liveMusicVolume, speakerDeviceId } = usePreferences();
  useEffect(() => controller.close, [controller]);
  useEffect(() => { controller.setVolume(liveMusicVolume); }, [controller, liveMusicVolume]);
  useEffect(() => { controller.setSpeaker(speakerDeviceId); }, [controller, speakerDeviceId]);
  useEffect(() => { controller.setAutoplay(liveMusicAutoplay); }, [controller, liveMusicAutoplay]);
  const playback = useMemo(
    () => ({ music, musicPosition, musicServer, musicLoading, musicError, ...controller.controls }),
    [controller, music, musicPosition, musicServer, musicLoading, musicError],
  );
  return { controller, playback };
}
