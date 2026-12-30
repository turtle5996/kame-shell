import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import {
  BoundedCache,
  driveKindLabel,
  FOLDER_MIME,
  formatFileSize,
  isPreviewableImageMime,
  isWorkspaceMime,
  stripAiWarning,
} from "../google";
import type { GoogleFile } from "../types";
import { BlobDownload } from "./BlobDownload";
import { DriveFolderPicker } from "./GoogleDriveFolderPicker";
import { EmptyTrashBar, SelectionBar, toggled } from "./GoogleSelection";
import { FolderIcon } from "./Icons";
import { ZoomableImage } from "./ImageViewer";
import { openExternal } from "./Markdown";
import { BUTTON, Empty, LoadError } from "./SettingsParts";
import { SplitPane } from "./SplitPane";

/** A place in the path. The recent files are in no folder. */
interface Crumb {
  id?: string;
  name: string;
}

const SOURCES: readonly Crumb[] = [
  { id: "root", name: "내 드라이브" },
  { id: "sharedWithMe", name: "공유 문서함" },
  { id: undefined, name: "최근 파일" },
  { id: "trash", name: "휴지통" },
];

const isFolder = (file: GoogleFile) => file.mime_type === FOLDER_MIME;

const CACHE_LIMIT = 20;
const LIST_CACHE_TTL_MS = 60_000;
const PREVIEW_CACHE_TTL_MS = 2 * 60_000;
const DRIVE_PAGE_SIZE = 50;

interface CachedDriveList {
  files: GoogleFile[];
  nextPage?: string;
}

interface DrivePaneProps {
  online: boolean;
  canModify: boolean;
  onOpenSettings: () => void;
}

export function DrivePane({ online, canModify, onOpenSettings }: DrivePaneProps) {
  const [path, setPath] = useState<Crumb[]>([SOURCES[0]!]);
  const [searchInput, setSearchInput] = useState("");
  const [query, setQuery] = useState("");
  const [files, setFiles] = useState<GoogleFile[]>();
  const [nextPage, setNextPage] = useState<string>();
  const [loading, setLoading] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [error, setError] = useState("");
  const [moreError, setMoreError] = useState("");
  const [selected, setSelected] = useState<GoogleFile>();
  const [revision, setRevision] = useState(0);
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const [working, setWorking] = useState(false);
  const [moving, setMoving] = useState(false);
  const [actionError, setActionError] = useState("");
  const listSeq = useRef(0);
  const listCache = useRef(new BoundedCache<CachedDriveList>(CACHE_LIMIT, LIST_CACHE_TTL_MS));
  const previewCache = useRef(new BoundedCache<string>(CACHE_LIMIT, PREVIEW_CACHE_TTL_MS));
  const prevListKey = useRef<string | undefined>(undefined);
  const reload = () => {
    listCache.current.clear();
    previewCache.current.clear();
    setActionError("");
    setRevision((n) => n + 1);
  };

  const source = path[0]!;
  const folderId = path.at(-1)!.id;
  // A search is across the whole drive.
  const request = {
    action: "drive",
    limit: DRIVE_PAGE_SIZE,
    ...(query ? { query } : folderId && { folder_id: folderId }),
  } as const;
  const listKey = query ? `q:${query}` : `f:${folderId ?? "__recent__"}`;

  useEffect(() => {
    if (!online) return;
    const seq = ++listSeq.current;
    const cached = listCache.current.get(listKey);
    const switchedKey = prevListKey.current !== listKey;
    prevListKey.current = listKey;
    if (switchedKey) {
      setPicked(new Set());
      setMoving(false);
    }
    setLoadingMore(false);
    setMoreError("");
    if (cached) {
      setFiles(cached.value.files);
      setNextPage(cached.value.nextPage);
      setError("");
      if (cached.fresh) {
        setLoading(false);
        return () => {
          listSeq.current++;
        };
      }
    } else if (switchedKey) {
      // The files of another place must not be there to click on meanwhile.
      setFiles(undefined);
      setNextPage(undefined);
      setError("");
    }
    setLoading(true);
    api
      .google(request)
      .then(
        (reply) => {
          if (listSeq.current !== seq) return;
          const loaded = { files: reply.files ?? [], nextPage: reply.next_page_token ?? undefined };
          listCache.current.set(listKey, loaded);
          setFiles(loaded.files);
          setNextPage(loaded.nextPage);
          setError("");
        },
        (e: Error) => {
          if (listSeq.current === seq && !cached) setError(e.message);
        },
      )
      .finally(() => {
        if (listSeq.current === seq) setLoading(false);
      });
    return () => {
      listSeq.current++;
    };
  }, [online, folderId, query, listKey, revision]);

  const loadMore = () => {
    if (!nextPage || loadingMore) return;
    const seq = listSeq.current;
    setLoadingMore(true);
    setMoreError("");
    api
      .google({ ...request, page_token: nextPage })
      .then(
        (reply) => {
          if (listSeq.current !== seq) return;
          const next = reply.next_page_token ?? undefined;
          setFiles((prev = []) => {
            const known = new Set(prev.map((f) => f.id));
            const merged = [...prev, ...(reply.files ?? []).filter((f) => !known.has(f.id))];
            listCache.current.set(listKey, { files: merged, nextPage: next });
            return merged;
          });
          setNextPage(next);
        },
        (e: Error) => {
          if (listSeq.current === seq) setMoreError(e.message);
        },
      )
      .finally(() => {
        if (listSeq.current === seq) setLoadingMore(false);
      });
  };

  const goTo = (next: Crumb[]) => {
    setPath(next);
    setQuery("");
    setSearchInput("");
  };
  const inTrash = !query && source.id === "trash";
  // Only what is still listed counts as picked.
  const pickedIds = (files ?? []).filter((f) => picked.has(f.id)).map((f) => f.id);

  /** Changes files, then asks for the list again. */
  const run = async (action: () => Promise<unknown>, gone: (id: string) => boolean) => {
    if (!online || working) return;
    setActionError("");
    setWorking(true);
    try {
      await action();
      listCache.current.clear();
      previewCache.current.clear();
      setFiles((prev) => prev?.filter((f) => !gone(f.id)));
      setSelected((prev) => (prev && gone(prev.id) ? undefined : prev));
      setPicked(new Set());
      setRevision((n) => n + 1);
    } catch (e) {
      // Some may have changed all the same.
      reload();
      setActionError((e as Error).message);
    } finally {
      setWorking(false);
    }
  };

  const modify = (change: { move_to?: string; trash?: boolean }) => {
    const ids = new Set(pickedIds);
    // Moved files stay among those found or recent.
    const leaves = change.trash !== undefined || (!query && !!folderId && change.move_to !== folderId);
    void run(
      () => api.google({ action: "modify_drive", ids: [...ids], ...change }),
      (id) => leaves && ids.has(id),
    );
  };

  const emptyTrash = () =>
    void run(
      () => api.google({ action: "empty_drive_trash" }),
      () => true,
    );

  const open = (file: GoogleFile) => {
    // What is in a trashed folder cannot be listed by itself.
    if (!isFolder(file) || inTrash) setSelected(file);
    // Where a found folder is in the drive is not known.
    else goTo([...(query ? [source] : path), { id: file.id, name: file.name }]);
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b border-line bg-panel px-4 py-2.5">
        <div className="flex gap-1.5">
          {SOURCES.map((item) => {
            const active = !query && source.id === item.id;
            return (
              <button
                key={item.name}
                type="button"
                aria-pressed={active}
                onClick={() => goTo([item])}
                className={`${BUTTON} ${active ? "border-shell/70 text-shell" : ""}`}
              >
                {item.name}
              </button>
            );
          })}
        </div>
        <form
          className="flex min-w-52 flex-1 items-center gap-1.5 sm:max-w-sm"
          onSubmit={(e) => {
            e.preventDefault();
            setQuery(searchInput.trim());
          }}
        >
          <input
            type="search"
            value={searchInput}
            onChange={(e) => {
              setSearchInput(e.target.value);
              if (e.target.value === "") setQuery("");
            }}
            placeholder="드라이브 전체 검색"
            aria-label="드라이브 전체 검색"
            className="min-w-0 flex-1 rounded-md border border-line bg-ink px-2.5 py-1 text-xs placeholder:text-muted"
          />
          <button type="submit" disabled={!online} className={BUTTON}>
            검색
          </button>
        </form>
        <button type="button" disabled={!online || loading} onClick={reload} className={`${BUTTON} ml-auto`}>
          {loading ? "불러오는 중…" : "새로고침"}
        </button>
      </div>

      {!query && (source.id === "root" || path.length > 1) && (
        <nav
          aria-label="폴더 경로"
          className="flex items-center gap-2 border-b border-line bg-panel/60 px-4 py-1.5 text-xs"
        >
          {path.length > 1 && (
            <button type="button" onClick={() => goTo(path.slice(0, -1))} className={BUTTON}>
              ↑ 상위 폴더
            </button>
          )}
          <ol className="flex min-w-0 flex-wrap items-center gap-1">
            {path.map((crumb, i) => {
              const last = i === path.length - 1;
              return (
                <li key={`${i}-${crumb.id}`} className="flex min-w-0 items-center gap-1">
                  {i > 0 && (
                    <span aria-hidden className="text-muted">
                      ›
                    </span>
                  )}
                  <button
                    type="button"
                    disabled={last}
                    aria-current={last ? "location" : undefined}
                    onClick={() => goTo(path.slice(0, i + 1))}
                    className={`max-w-56 truncate rounded px-1 py-0.5 ${
                      last ? "font-medium text-text" : "text-muted hover:bg-raised hover:text-text"
                    }`}
                  >
                    {crumb.name}
                  </button>
                </li>
              );
            })}
          </ol>
        </nav>
      )}

      {!canModify && (
        <div className="flex items-center justify-between gap-2 border-b border-line bg-raised/60 px-4 py-1.5 text-xs text-muted">
          <span>이동·휴지통 기능을 사용하려면 계정 설정에서 Google을 다시 연결해 주세요.</span>
          <button type="button" onClick={onOpenSettings} className={BUTTON}>
            계정 설정
          </button>
        </div>
      )}
      {actionError && (
        <div className="flex items-center justify-between gap-2 border-b border-danger/30 bg-danger/10 px-4 py-1.5 text-xs text-danger">
          <span>{actionError}</span>
          <button type="button" onClick={() => setActionError("")} className="hover:underline">
            닫기
          </button>
        </div>
      )}
      {inTrash && (
        <EmptyTrashBar
          disabled={!online || working || !canModify || !(files?.length || nextPage)}
          onEmpty={emptyTrash}
        />
      )}

      <SplitPane
        storageKey="kame-google-drive-split"
        left={
          <div className="min-h-0 flex-1 overflow-y-auto">
            {error ? (
              <div className="p-3">
                <LoadError what="파일 목록을" error={error} onRetry={reload} />
              </div>
            ) : !files ? (
              <div className="p-6">
                <Empty>{online ? "불러오는 중…" : "서버에 연결되면 표시됩니다."}</Empty>
              </div>
            ) : files.length === 0 && !nextPage ? (
              <div className="p-6">
                <Empty>{query ? "검색된 파일이 없습니다." : "파일이 없습니다."}</Empty>
              </div>
            ) : (
              <>
                {canModify && files.length > 0 && (
                  <SelectionBar
                    total={files.length}
                    count={pickedIds.length}
                    onAll={(all) => setPicked(new Set(all ? files.map((f) => f.id) : []))}
                    onClear={() => setPicked(new Set())}
                  >
                    {inTrash ? (
                      <button type="button" disabled={!online || working} onClick={() => modify({ trash: false })} className={BUTTON}>
                        복원
                      </button>
                    ) : (
                      <>
                        <button type="button" disabled={!online || working} onClick={() => setMoving(true)} className={BUTTON}>
                          이동
                        </button>
                        <button type="button" disabled={!online || working} onClick={() => modify({ trash: true })} className={BUTTON}>
                          휴지통
                        </button>
                      </>
                    )}
                  </SelectionBar>
                )}
                <ul className="divide-y divide-line">
                  {files.map((file) => (
                    <li key={file.id} className="flex items-center">
                      {canModify && (
                        <input
                          type="checkbox"
                          checked={picked.has(file.id)}
                          onChange={() => setPicked((prev) => toggled(prev, file.id))}
                          aria-label={`${file.name} 선택`}
                          className="ml-3.5 shrink-0"
                        />
                      )}
                      <button
                        type="button"
                        onClick={() => open(file)}
                        className={`flex min-w-0 flex-1 items-center gap-2.5 px-3.5 py-2.5 text-left transition-colors ${
                          selected?.id === file.id ? "bg-shell-deep/35" : "hover:bg-raised"
                        }`}
                      >
                        {isFolder(file) && <FolderIcon className="text-shell" />}
                        <span className="min-w-0 flex-1">
                          <span className="block truncate text-xs font-medium text-text">{file.name}</span>
                          <span className="mt-0.5 flex items-center justify-between gap-2 text-[11px] text-muted">
                            <span className="truncate">
                              {[driveKindLabel(file.mime_type), formatFileSize(file.size)].filter(Boolean).join(" · ")}
                            </span>
                            <span className="shrink-0 tabular-nums">{file.modified_at.slice(0, 10)}</span>
                          </span>
                        </span>
                        {isFolder(file) && !inTrash && (
                          <span aria-hidden className="text-base text-muted">
                            ›
                          </span>
                        )}
                      </button>
                    </li>
                  ))}
                </ul>
                {nextPage && (
                  <div className="space-y-2 p-3 text-center text-xs">
                    {moreError && <p className="text-danger">{moreError}</p>}
                    <button type="button" disabled={!online || loadingMore} onClick={loadMore} className={BUTTON}>
                      {loadingMore ? "불러오는 중…" : "더 불러오기"}
                    </button>
                  </div>
                )}
              </>
            )}
          </div>
        }
        right={
          selected ? (
            <DrivePreview key={selected.id} file={selected} textCache={previewCache.current} />
          ) : (
            <div className="flex-1 bg-panel/40 p-5">
              <Empty>목록에서 파일을 선택하면 미리보기가 표시됩니다.</Empty>
            </div>
          )
        }
      />
      {moving && pickedIds.length > 0 && (
        <DriveFolderPicker
          excluded={new Set(pickedIds)}
          current={query ? undefined : folderId}
          onClose={() => setMoving(false)}
          onPick={(to) => {
            setMoving(false);
            modify({ move_to: to });
          }}
        />
      )}
    </div>
  );
}

type Preview = { kind: "image"; blob: Blob; url: string } | { kind: "text"; text: string };

function DrivePreview({ file, textCache }: { file: GoogleFile; textCache: BoundedCache<string> }) {
  const [preview, setPreview] = useState<Preview>();
  const [error, setError] = useState("");
  const [revision, setRevision] = useState(0);
  const { id, link, name } = file;
  const image = isPreviewableImageMime(file.mime_type);

  useEffect(() => {
    const abort = new AbortController();
    let url: string | undefined;
    let cachedText: { value: string; fresh: boolean } | undefined;
    setError("");
    if (!image) {
      cachedText = textCache.get(id);
      if (cachedText) {
        setPreview({ kind: "text", text: cachedText.value });
        if (cachedText.fresh) {
          return () => {
            abort.abort();
          };
        }
      }
    }
    const load = async (): Promise<Preview | undefined> => {
      if (!image) {
        const reply = await api.google({ action: "read_file", id });
        const text = reply.files?.[0]?.content ?? stripAiWarning(reply.text);
        textCache.set(id, text);
        return { kind: "text", text };
      }
      const blob = await api.googleDriveMediaBlob(id, abort.signal);
      if (abort.signal.aborted) return undefined;
      url = URL.createObjectURL(blob);
      return { kind: "image", blob, url };
    };
    load().then(
      (found) => {
        if (!abort.signal.aborted) setPreview(found);
      },
      (e: Error) => {
        if (!abort.signal.aborted && !cachedText) setError(e.message);
      },
    );
    return () => {
      abort.abort();
      if (url) URL.revokeObjectURL(url);
      setPreview(undefined);
    };
  }, [id, image, revision, textCache]);

  return (
    <article className="flex min-h-0 flex-1 flex-col bg-panel/40">
      <header className="flex flex-wrap items-center gap-2 border-b border-line px-5 py-3">
        <div className="min-w-0 flex-1 basis-48">
          <h2 title={name} className="selectable truncate text-base font-semibold">
            {name}
          </h2>
          <p className="text-xs text-muted">
            {[driveKindLabel(file.mime_type), formatFileSize(file.size), `수정 ${file.modified_at.slice(0, 10)}`]
              .filter(Boolean)
              .join(" · ")}
          </p>
        </div>
        {!isWorkspaceMime(file.mime_type) && (
          <BlobDownload
            name={name}
            load={async () => (preview?.kind === "image" ? preview.blob : await api.googleDriveMediaBlob(id))}
          />
        )}
        {link && (
          <button type="button" onClick={() => openExternal(link)} className={BUTTON}>
            브라우저에서 열기
          </button>
        )}
      </header>
      {preview?.kind === "image" ? (
        <ZoomableImage
          src={preview.url}
          alt={name}
          metaSuffix={formatFileSize(preview.blob.size)}
          padding={24}
          variant="pane"
        />
      ) : (
        <div className="min-h-0 flex-1 overflow-y-auto p-5">
          {error ? (
            <LoadError
              what="파일 내용을"
              error={error}
              onRetry={() => {
                textCache.delete(id);
                setRevision((n) => n + 1);
              }}
            />
          ) : !preview ? (
            <Empty>파일 내용을 불러오는 중…</Empty>
          ) : (
            <div className="selectable mx-auto max-w-3xl text-xs leading-6 break-words whitespace-pre-wrap text-text">
              {preview.text}
            </div>
          )}
        </div>
      )}
    </article>
  );
}
