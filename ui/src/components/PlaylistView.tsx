import { useEffect, useState } from "react";
import { api } from "../api";
import { usePreferences } from "../preferences";
import type { MusicPlaylist } from "../types";
import { useLiveVoiceContext } from "../useLiveVoice";
import { MUSIC_BUTTON } from "./LiveMusicControls";

const field = "min-w-0 flex-1 rounded-lg border border-line bg-ink px-2 py-1.5";

export default function PlaylistView({ onBack }: { onBack: () => void }) {
  const live = useLiveVoiceContext();
  const { liveCallServer } = usePreferences();
  const server = live.musicServer ?? liveCallServer;
  const [selected, setSelected] = useState("");
  const [lists, setLists] = useState<MusicPlaylist[]>([]);
  const [creating, setCreating] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [name, setName] = useState("");
  const [query, setQuery] = useState("");
  const [playQuery, setPlayQuery] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [loading, setLoading] = useState(true);
  const list = lists.find((item) => item.id === selected) ?? lists[0];

  async function run(action: () => Promise<void>) {
    if (busy) return;
    setBusy(true);
    setError("");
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

  useEffect(() => {
    let stale = false;
    setLoading(true);
    setError("");
    setSelected("");
    setDeleting(false);
    api.listMusicPlaylists(server).then(
      (items) => { if (!stale) setLists(items); },
      (err) => {
        if (stale) return;
        setLists([]);
        setError(err instanceof Error ? err.message : "재생목록을 불러오지 못했습니다.");
      },
    ).finally(() => { if (!stale) setLoading(false); });
    return () => { stale = true; };
  }, [server]);

  return (
    <section aria-label="재생목록" className="absolute inset-0 flex flex-col bg-ink">
      <header className="flex flex-wrap items-center gap-x-3 gap-y-2 border-b border-line px-3 py-2">
        <button
          type="button"
          autoFocus
          onClick={onBack}
          title="Esc"
          className="shrink-0 rounded-md px-2 py-1 text-muted hover:bg-raised hover:text-text"
        >
          ← 허브로
        </button>
        <h1 className="text-sm font-semibold">재생목록</h1>
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto p-4">
        <div className="mx-auto max-w-2xl space-y-3 text-sm">
          <form className="flex gap-1" onSubmit={(e) => {
            e.preventDefault();
            if (playQuery.trim()) void live.playMusic(playQuery.trim());
          }}>
            <input className={field} aria-label="바로 재생할 곡" placeholder="유튜브 주소 또는 곡명·가수"
              value={playQuery} onChange={(e) => setPlayQuery(e.target.value)} />
            <button className={`${MUSIC_BUTTON} text-shell`} disabled={!playQuery.trim()}>곡 바로 재생</button>
          </form>
          {live.musicLoading && <p role="status" className="text-muted">곡을 불러오는 중…</p>}
          {live.musicError && <p role="alert" className="text-danger">{live.musicError}</p>}
          {error && <p role="alert" className="text-danger">{error}</p>}
          {loading ? <p className="text-muted">불러오는 중…</p> : (
            <fieldset disabled={busy} className="flex min-w-0 flex-col gap-4 rounded-xl border border-line bg-panel p-4 disabled:opacity-60">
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
                  <button className={MUSIC_BUTTON} disabled={!name.trim()}>만들기</button>
                  {list && <button type="button" className={MUSIC_BUTTON} onClick={() => setCreating(false)}>취소</button>}
                </form>
              ) : (
                <>
                  <div className="flex gap-1">
                    <select className={field} aria-label="재생목록 선택" value={list.id}
                      onChange={(e) => { setSelected(e.target.value); setDeleting(false); }}>
                      {lists.map((item) => <option key={item.id} value={item.id}>{item.name}</option>)}
                    </select>
                    <button type="button" className={MUSIC_BUTTON} onClick={() => { setCreating(true); setDeleting(false); }}>새 목록</button>
                    <button type="button" className={`${MUSIC_BUTTON} text-danger`} onClick={() => setDeleting(!deleting)}>삭제</button>
                  </div>
                  {deleting && (
                    <div className="flex items-center gap-1">
                      <span className="mr-auto">목록을 삭제할까요?</span>
                      <button type="button" className={MUSIC_BUTTON} onClick={() => setDeleting(false)}>취소</button>
                      <button type="button" className={`${MUSIC_BUTTON} text-danger`} onClick={() => void run(async () => {
                        await api.deleteMusicPlaylist(list.id, server);
                        setDeleting(false);
                        await refresh();
                      })}>목록 삭제</button>
                    </div>
                  )}
                  <div className="flex items-center gap-1">
                    <span className="mr-auto text-muted">{list.tracks.length}곡</span>
                    <button type="button" className={`${MUSIC_BUTTON} text-shell`} disabled={!list.tracks.length}
                      onClick={() => live.playPlaylist(list.id)}>전체 재생</button>
                    <button type="button" className={MUSIC_BUTTON} disabled={!list.tracks.length}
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
                    <button className={MUSIC_BUTTON} disabled={!query.trim()}>곡 추가</button>
                  </form>
                  {!list.tracks.length && <p className="py-6 text-center text-muted">첫 곡을 추가해 보세요.</p>}
                  <ol className="divide-y divide-line overflow-y-auto">
                    {list.tracks.map((track) => (
                      <li key={track.id} className="flex items-center gap-2 py-3">
                        <button type="button" className="p-1 text-shell hover:text-text" aria-label={`${track.title} 재생`}
                          onClick={() => void live.playMusic(track.query)}>▶</button>
                        <div className="min-w-0 flex-1">
                          <p className="truncate" title={track.title}>{track.title}</p>
                          {track.channel && <p className="truncate text-[11px] text-muted">{track.channel}</p>}
                        </div>
                        <button type="button" className="p-1 text-muted hover:text-danger" aria-label={`${track.title} 삭제`}
                          onClick={() => void run(async () => {
                            await api.deleteMusicPlaylistTrack(list.id, track.id, server);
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
      </div>
    </section>
  );
}
