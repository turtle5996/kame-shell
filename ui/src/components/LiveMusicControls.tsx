import { useState } from "react";
import { api } from "../api";
import { usePreferences } from "../preferences";
import type { MusicPlaylist } from "../types";
import type { LiveVoice } from "../useLiveVoice";

const button = "shrink-0 rounded-lg border border-line px-2 py-1 hover:bg-line disabled:opacity-40";
const field = "min-w-0 flex-1 rounded-lg border border-line bg-ink px-2 py-1.5";

interface Props {
  live: LiveVoice;
  selected: string;
  setSelected: (id: string) => void;
}

export function LiveMusicControls({ live, selected, setSelected }: Props) {
  const { music, musicServer } = live;
  const { liveCallServer } = usePreferences();
  const server = musicServer ?? liveCallServer;
  const [open, setOpen] = useState(false);
  const [lists, setLists] = useState<MusicPlaylist[]>([]);
  const [creating, setCreating] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [name, setName] = useState("");
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const list = lists.find((item) => item.id === selected) ?? lists[0];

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

  async function refresh() {
    setLists(await api.listMusicPlaylists(server));
  }

  async function saveCurrent() {
    if (!music) return;
    const available = open ? lists : await api.listMusicPlaylists(server);
    const target = available.find((item) => item.id === selected) ?? available[0]
      ?? await api.createMusicPlaylist("기본 재생목록", server);
    await api.addMusicPlaylistTrack(target.id, {
      query: music.url || [music.title, music.channel].filter(Boolean).join(" "),
      title: music.title,
      channel: music.channel,
    }, server);
    setSelected(target.id);
    setNotice(`‘${target.name}’에 추가했습니다.`);
    if (open) await refresh();
  }

  return (
    <div className="flex min-w-0 flex-col gap-2 border-t border-line pt-2">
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
              title={list ? `${list.name}에 추가` : "현재 곡을 재생목록에 추가"}
              onClick={() => void run(saveCurrent)}>+ 재생목록</button>
          </div>
        </div>
      )}

      <button type="button" className="flex items-center justify-between py-1 font-medium hover:text-shell"
        aria-expanded={open} disabled={busy} onClick={() => {
          if (!open) void run(refresh);
          setOpen(!open);
          setDeleting(false);
        }}>
        재생목록
        <svg aria-hidden className={open ? "rotate-180" : ""} width="14" height="14" viewBox="0 0 16 16">
          <path d="M3 6l5 5 5-5" fill="none" stroke="currentColor" strokeWidth="1.5" />
        </svg>
      </button>
      {notice && <p role="status" className="break-words text-shell">{notice}</p>}
      {error && <p role="alert" className="break-words text-danger">{error}</p>}
      {open && (
        <fieldset disabled={busy} className="flex min-w-0 flex-col gap-2 disabled:opacity-60">
          {creating || !list ? (
            <form className="flex gap-1" onSubmit={(e) => {
              e.preventDefault();
              if (!name.trim()) return;
              void run(async () => {
                const created = await api.createMusicPlaylist(name.trim(), server);
                setSelected(created.id);
                setName("");
                setCreating(false);
                await refresh();
              });
            }}>
              <input className={field} aria-label="재생목록 이름" placeholder="새 재생목록 이름"
                value={name} onChange={(e) => setName(e.target.value)} />
              <button className={button} disabled={!name.trim()}>만들기</button>
              {list && <button type="button" className={button} onClick={() => setCreating(false)}>취소</button>}
            </form>
          ) : (
            <>
              <div className="flex gap-1">
                <select className={field} aria-label="재생목록 선택" value={list.id}
                  onChange={(e) => { setSelected(e.target.value); setDeleting(false); setNotice(""); }}>
                  {lists.map((item) => <option key={item.id} value={item.id}>{item.name}</option>)}
                </select>
                <button type="button" className={button} onClick={() => { setCreating(true); setDeleting(false); }}>새 목록</button>
                <button type="button" className={`${button} text-danger`} onClick={() => setDeleting(!deleting)}>삭제</button>
              </div>
              {deleting && (
                <div className="flex items-center gap-1">
                  <span className="mr-auto">목록을 삭제할까요?</span>
                  <button type="button" className={button} onClick={() => setDeleting(false)}>취소</button>
                  <button type="button" className={`${button} text-danger`} onClick={() => void run(async () => {
                    await api.deleteMusicPlaylist(list.id, server);
                    setDeleting(false);
                    await refresh();
                  })}>목록 삭제</button>
                </div>
              )}
              <div className="flex items-center gap-1">
                <span className="mr-auto text-muted">{list.tracks.length}곡</span>
                <button type="button" className={`${button} text-shell`} disabled={!list.tracks.length || live.status !== "live"}
                  onClick={() => live.playPlaylist(list.id)}>전체 재생</button>
                <button type="button" className={button} disabled={!list.tracks.length || live.status !== "live"}
                  onClick={() => live.playPlaylist(list.id, true)}>셔플 재생</button>
              </div>
              <form className="flex gap-1" onSubmit={(e) => {
                e.preventDefault();
                if (!query.trim()) return;
                void run(async () => {
                  await api.addMusicPlaylistTrack(list.id, { query: query.trim() }, server);
                  setQuery("");
                  await refresh();
                });
              }}>
                <input className={field} aria-label="추가할 곡" placeholder="유튜브 주소 또는 곡명·가수"
                  value={query} onChange={(e) => setQuery(e.target.value)} />
                <button className={button} disabled={!query.trim()}>곡 추가</button>
              </form>
              <ol className="max-h-48 divide-y divide-line overflow-y-auto">
                {list.tracks.map((track) => (
                  <li key={track.id} className="flex items-center gap-2 py-1">
                    <div className="min-w-0 flex-1">
                      <p className="truncate" title={track.title}>{track.title}</p>
                      {track.channel && <p className="truncate text-[11px] text-muted">{track.channel}</p>}
                    </div>
                    <button type="button" className="p-1 text-muted hover:text-danger" aria-label={`${track.title} 삭제`}
                      onClick={() => void run(async () => {
                        await api.removeMusicPlaylistTrack(list.id, track.id, server);
                        await refresh();
                      })}>삭제</button>
                  </li>
                ))}
              </ol>
            </>
          )}
        </fieldset>
      )}
    </div>
  );
}
