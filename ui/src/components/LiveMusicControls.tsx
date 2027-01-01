import { useEffect, useState } from "react";
import { api } from "../api";
import { setPreferences, usePreferences } from "../preferences";
import type { LiveVoice } from "../useLiveVoice";

export const MUSIC_BUTTON = "shrink-0 rounded-lg border border-line px-2 py-1 hover:bg-line disabled:opacity-40";

export function LiveMusicControls({ live }: { live: LiveVoice }) {
  const { music, musicServer, musicLoading, musicError } = live;
  const { liveCallServer, liveMusicAutoplay, liveMusicVolume } = usePreferences();
  const server = musicServer ?? liveCallServer;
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

  async function saveCurrent() {
    if (!music) return;
    const available = await api.listMusicPlaylists(server);
    const target = available.find((item) => item.id === music.playlistId) ?? available[0]
      ?? await api.createMusicPlaylist("기본 재생목록", server);
    await api.addMusicPlaylistTrack(target.id, {
      query: music.url || [music.title, music.channel].filter(Boolean).join(" "),
      title: music.title,
      channel: music.channel,
    }, server);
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
          <div className="flex flex-wrap items-center gap-1">
            <button type="button" className={MUSIC_BUTTON} onClick={music.paused ? live.resumeMusic : live.pauseMusic}>
              {music.paused ? "이어듣기" : "일시정지"}
            </button>
            {(music.playlistId || liveMusicAutoplay) && <button type="button" className={MUSIC_BUTTON} onClick={live.nextMusic}>다음 곡</button>}
            <button type="button" className={MUSIC_BUTTON} onClick={live.stopMusic}>정지</button>
            <button type="button" className={`${MUSIC_BUTTON} ml-auto text-shell`} disabled={busy}
              title="현재 곡을 재생목록에 추가"
              onClick={() => void run(saveCurrent)}>+ 재생목록</button>
          </div>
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
