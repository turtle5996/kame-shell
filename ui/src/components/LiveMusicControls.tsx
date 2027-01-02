import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import { setPreferences, usePreferences } from "../preferences";
import type { MusicPlaylist } from "../types";
import type { LiveVoice } from "../useLiveVoice";

export const MUSIC_BUTTON = "shrink-0 rounded-lg border border-line px-2 py-1 hover:bg-line disabled:opacity-40";

function formatDuration(seconds: number): string {
  const safe = Math.max(0, Math.floor(seconds));
  const m = Math.floor(safe / 60);
  const s = safe % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

export function LiveMusicControls({ live }: { live: LiveVoice }) {
  const { music, musicPosition, musicServer, musicLoading, musicError } = live;
  const { liveCallServer, liveMusicAutoplay, liveMusicVolume } = usePreferences();
  const server = musicServer ?? liveCallServer;
  const [picker, setPicker] = useState(false);
  const [showQueue, setShowQueue] = useState(false);
  const [scrubSecs, setScrubSecs] = useState<number | null>(null);
  const [lists, setLists] = useState<MusicPlaylist[]>();
  const [name, setName] = useState("");
  const container = useRef<HTMLDivElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!picker) return;
    let stale = false;
    setLists(undefined);
    api.listMusicPlaylists(server).then(
      (items) => { if (!stale) setLists(items); },
      (err) => {
        if (stale) return;
        setError(err instanceof Error ? err.message : "재생목록을 불러오지 못했습니다.");
        setPicker(false);
      },
    );
    function dismiss(event: Event) {
      const target = event.target as Node;
      if (!container.current?.contains(target) && !toggle.current?.contains(target)) setPicker(false);
    }
    document.addEventListener("pointerdown", dismiss);
    return () => {
      stale = true;
      document.removeEventListener("pointerdown", dismiss);
    };
  }, [picker, server]);

  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const [error, setError] = useState("");
  useEffect(() => {
    if (!notice) return;
    const timer = window.setTimeout(() => setNotice(""), 3000);
    return () => window.clearTimeout(timer);
  }, [notice]);

  async function run(action: () => Promise<void>) {
    if (busy) return;
    setBusy(true);
    setError("");
    setNotice("");
    try {
      await action();
    } catch (err) {
      setError(err instanceof Error ? err.message : "재생목록을 불러오지 못했습니다.");
    } finally {
      setBusy(false);
    }
  }

  async function saveCurrent(selected?: MusicPlaylist) {
    if (!music) return;
    const target = selected ?? await api.createMusicPlaylist(name.trim(), server);
    if (!selected) {
      setLists((items) => [...(items ?? []), target]);
      setName("");
    }
    await api.addMusicPlaylistTrack(target.id, {
      query: music.url || [music.title, music.channel].filter(Boolean).join(" "),
      title: music.title,
      channel: music.channel,
    }, server);
    setPicker(false);
    setNotice(`‘${target.name}’에 추가했습니다.`);
  }

  return (
    <div className="flex min-w-0 flex-col gap-2 border-t border-line p-2 text-xs">
      {!music && musicLoading && (
        <div className="flex items-center gap-2">
          <span role="status" className="mr-auto text-muted">곡을 불러오는 중…</span>
          <button type="button" className={MUSIC_BUTTON} onClick={live.stopMusic}>정지</button>
        </div>
      )}
      {music && (
        <div className="flex flex-col gap-2 rounded-xl bg-raised p-2">
          <div className="flex items-center gap-2">
            <span className="min-w-0 flex-1 truncate font-medium" title={music.title}>{music.title}</span>
            {music.playlistId && (
              <span className="max-w-[48%] truncate rounded-full bg-shell/10 px-2 py-0.5 text-[11px] text-shell">
                {music.playlistName || "재생목록"}
                {music.queueIndex != null && music.queueLen != null && ` ${music.queueIndex + 1}/${music.queueLen}`}
              </span>
            )}
          </div>
          {music.durationSecs != null && music.durationSecs > 0 && (
            <div className="flex items-center gap-2">
              <span className="w-8 shrink-0 text-right tabular-nums text-[11px] text-muted">
                {formatDuration(Math.min(scrubSecs ?? musicPosition, music.durationSecs))}
              </span>
              <input
                type="range"
                min={0}
                max={music.durationSecs}
                step={1}
                aria-label="재생 위치"
                className="min-w-0 flex-1 accent-shell"
                value={Math.min(scrubSecs ?? musicPosition, music.durationSecs)}
                onChange={(e) => setScrubSecs(Number(e.target.value))}
                onPointerUp={(e) => {
                  const target = Number((e.target as HTMLInputElement).value);
                  setScrubSecs(null);
                  live.seekMusic(target);
                }}
                onKeyUp={(e) => {
                  if (e.key.startsWith("Arrow") || e.key === "Home" || e.key === "End") {
                    const target = Number((e.target as HTMLInputElement).value);
                    setScrubSecs(null);
                    live.seekMusic(target);
                  }
                }}
              />
              <span className="w-8 shrink-0 tabular-nums text-[11px] text-muted">
                {formatDuration(music.durationSecs)}
              </span>
            </div>
          )}
          <div className="flex flex-wrap items-center gap-1">
            <button type="button" className={MUSIC_BUTTON} onClick={music.paused ? live.resumeMusic : live.pauseMusic}>
              {music.paused ? "이어듣기" : "일시정지"}
            </button>
            {(music.playlistId || liveMusicAutoplay) && <button type="button" className={MUSIC_BUTTON} onClick={live.nextMusic}>다음 곡</button>}
            <button type="button" className={MUSIC_BUTTON} onClick={live.stopMusic}>정지</button>
            {music.queueItems.length > 0 && (
              <>
                <button
                  type="button"
                  aria-pressed={music.queueShuffled}
                  title="남은 대기열 셔플"
                  className={`${MUSIC_BUTTON} ${music.queueShuffled ? "border-shell/40 bg-shell/10 text-shell" : ""}`}
                  onClick={live.shuffleQueue}
                >
                  셔플
                </button>
                <button
                  type="button"
                  aria-expanded={showQueue}
                  title="재생 순서 보기"
                  className={`${MUSIC_BUTTON} ${showQueue ? "border-shell/40 bg-shell/10 text-shell" : ""}`}
                  onClick={() => setShowQueue(!showQueue)}
                >
                  순서
                </button>
              </>
            )}
            <button type="button" className={`${MUSIC_BUTTON} ml-auto text-shell`} disabled={busy}
              title="현재 곡을 재생목록에 추가"
              ref={toggle} aria-expanded={picker}
              onClick={() => {
                setNotice("");
                setError("");
                setPicker(!picker);
              }}>+ 재생목록</button>
          </div>
          {music.queueItems.length > 0 && music.queueIndex != null && (
            <div className="truncate text-[11px] text-muted">
              {music.queueIndex + 1 < music.queueItems.length
                ? `다음 곡: ${music.queueItems[music.queueIndex + 1]!.title}`
                : liveMusicAutoplay
                  ? "다음: 추천곡 자동재생"
                  : "마지막 곡"}
            </div>
          )}
          {showQueue && music.queueItems.length > 0 && (
            <div className="max-h-40 space-y-0.5 overflow-y-auto rounded-lg border border-line bg-panel p-1.5">
              {music.queueItems.map((item, idx) => {
                const isCurrent = idx === music.queueIndex;
                const isNext = music.queueIndex != null && idx === music.queueIndex + 1;
                const isPast = music.queueIndex != null && idx < music.queueIndex;
                return (
                  <div
                    key={`${idx}-${item.title}`}
                    className={`flex items-center gap-2 rounded-md px-1.5 py-1 text-[11px] ${
                      isCurrent ? "bg-shell/10 font-medium text-shell" : isPast ? "text-muted opacity-60" : ""
                    }`}
                  >
                    <span className="w-4 shrink-0 text-right tabular-nums text-muted">{idx + 1}</span>
                    <span className="min-w-0 flex-1 truncate" title={item.title}>{item.title}</span>
                    {isCurrent && <span className="shrink-0 text-[10px]">재생 중</span>}
                    {isNext && <span className="shrink-0 text-[10px] text-muted">다음</span>}
                  </div>
                );
              })}
              {liveMusicAutoplay && (
                <div className="border-t border-line px-1.5 pt-1 text-[11px] text-muted">
                  재생목록 종료 후 추천곡 자동재생
                </div>
              )}
            </div>
          )}
          {picker && (
            <div ref={container} className="space-y-1 rounded-lg border border-line bg-panel p-1.5">
              {!lists ? <p role="status">재생목록을 불러오는 중…</p> : (
                <>
                  <div className="max-h-32 overflow-y-auto">
                    {lists.map((item) => (
                      <button key={item.id} type="button" disabled={busy}
                        className="flex w-full justify-between gap-2 rounded-md px-2 py-1.5 hover:bg-raised"
                        onClick={() => void run(() => saveCurrent(item))}>
                        <span className="truncate">{item.name}</span>
                        <span className="shrink-0 text-muted">{item.tracks.length}곡</span>
                      </button>
                    ))}
                  </div>
                  <form className="flex gap-1" onSubmit={(event) => {
                    event.preventDefault();
                    if (name.trim()) void run(() => saveCurrent());
                  }}>
                    <input aria-label="새 재생목록 이름" placeholder="새 재생목록 이름" value={name}
                      className="min-w-0 flex-1 rounded-md bg-ink px-2" disabled={busy}
                      onChange={(event) => setName(event.target.value)} />
                    <button className={MUSIC_BUTTON} disabled={busy || !name.trim()}>만들고 추가</button>
                  </form>
                </>
              )}
            </div>
          )}
          <div className="flex items-center gap-2">
            <button type="button" aria-pressed={liveMusicAutoplay} title="재생이 끝나면 추천곡을 이어서 재생"
              className={`shrink-0 rounded-lg border px-2 py-1 ${liveMusicAutoplay
                ? "border-shell/40 bg-shell/10 text-shell" : "border-line text-muted hover:bg-line"}`}
              onClick={() => setPreferences({ liveMusicAutoplay: !liveMusicAutoplay })}>
              자동재생 {liveMusicAutoplay ? "ON" : "OFF"}
            </button>
            <input type="range" min={0} max={100} step={1} aria-label="음악 볼륨"
              className="min-w-0 flex-1 accent-shell"
              value={Math.round(liveMusicVolume * 100)}
              onChange={(e) => setPreferences({ liveMusicVolume: Number(e.target.value) / 100 })} />
            <span className="w-8 text-right tabular-nums text-muted">{Math.round(liveMusicVolume * 100)}%</span>
          </div>
        </div>
      )}

      {notice && <p role="status" className="break-words text-shell">{notice}</p>}
      {musicError && <p role="alert" className="break-words text-danger">{musicError}</p>}
      {error && <p role="alert" className="break-words text-danger">{error}</p>}
    </div>
  );
}

export function FloatingMusicPlayer({ live }: { live: LiveVoice }) {
  const [expanded, setExpanded] = useState(false);
  return (
    <aside aria-label="음악 플레이어"
      className="m-2 max-h-[50%] max-w-[calc(100%-1rem)] shrink-0 self-end overflow-y-auto rounded-2xl border border-line bg-panel text-xs shadow-lg">
      <button type="button" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}
        className="flex w-full items-center gap-2 px-3 py-2 hover:bg-raised">
        <span className="text-shell">♫</span>
        <span className="max-w-56 truncate">{live.music?.title || live.musicError || "곡을 불러오는 중…"}</span>
        <span className="ml-auto text-muted">{expanded ? "접기" : "펼치기"}</span>
      </button>
      {expanded && (
        <div className="w-80 max-w-full">
          <LiveMusicControls key={live.music?.trackId} live={live} />
        </div>
      )}
    </aside>
  );
}
