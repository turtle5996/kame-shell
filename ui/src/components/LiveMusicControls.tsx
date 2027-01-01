import { useEffect, useState } from "react";
import { api } from "../api";
import { usePreferences } from "../preferences";
import type { LiveVoice } from "../useLiveVoice";

const button = "shrink-0 rounded-lg border border-line px-2 py-1 hover:bg-line disabled:opacity-40";
export function LiveMusicControls({ live }: { live: LiveVoice }) {
  const { music, musicServer } = live;
  const { liveCallServer } = usePreferences();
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
            <button type="button" className={button} onClick={music.paused ? live.resumeMusic : live.pauseMusic}>
              {music.paused ? "이어듣기" : "일시정지"}
            </button>
            {music.playlistId && <button type="button" className={button} onClick={live.nextMusic}>다음 곡</button>}
            <button type="button" className={button} onClick={live.stopMusic}>정지</button>
            <button type="button" className={`${button} ml-auto text-shell`} disabled={busy}
              title="현재 곡을 재생목록에 추가"
              onClick={() => void run(saveCurrent)}>+ 재생목록</button>
          </div>
        </div>
      )}

      {notice && <p role="status" className="break-words text-shell">{notice}</p>}
      {error && <p role="alert" className="break-words text-danger">{error}</p>}
    </div>
  );
}
