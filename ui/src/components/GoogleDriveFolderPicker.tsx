import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import { FOLDER_MIME } from "../google";
import type { GoogleFile } from "../types";
import { FolderIcon } from "./Icons";
import { BUTTON, Empty, LoadError, PRIMARY } from "./SettingsParts";

const PAGE_SIZE = 100;

/** Folders come first, so no more pages are needed once a file shows up. */
async function foldersIn(id: string): Promise<GoogleFile[]> {
  const folders: GoogleFile[] = [];
  let page: string | undefined;
  do {
    const reply = await api.google({ action: "drive", folder_id: id, limit: PAGE_SIZE, page_token: page });
    const files = reply.files ?? [];
    const found = files.filter((f) => f.mime_type === FOLDER_MIME);
    folders.push(...found);
    page = found.length === files.length ? (reply.next_page_token ?? undefined) : undefined;
  } while (page);
  return folders;
}

interface FolderPickerProps {
  /** What is being moved, which cannot be moved into itself. */
  excluded: ReadonlySet<string>;
  /** Where it is now, if known. */
  current?: string;
  onClose: () => void;
  onPick: (id: string) => void;
}

export function DriveFolderPicker({ excluded, current, onClose, onPick }: FolderPickerProps) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [path, setPath] = useState([{ id: "root", name: "내 드라이브" }]);
  const [folders, setFolders] = useState<GoogleFile[]>();
  const [error, setError] = useState("");
  const [revision, setRevision] = useState(0);
  const here = path.at(-1)!;

  useEffect(() => {
    dialog.current?.showModal();
  }, []);

  useEffect(() => {
    let live = true;
    setFolders(undefined);
    setError("");
    foldersIn(here.id).then(
      (found) => live && setFolders(found),
      (e: Error) => live && setError(e.message),
    );
    return () => {
      live = false;
    };
  }, [here.id, revision]);

  const shown = folders?.filter((f) => !excluded.has(f.id));

  return (
    <dialog
      ref={dialog}
      aria-label="이동할 폴더 선택"
      className="modal"
      onKeyDown={(e) => e.stopPropagation()}
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      onPointerDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="space-y-3 px-5 py-4">
        <h2 className="text-[15px] font-semibold">이동할 폴더 선택</h2>
        <nav aria-label="폴더 경로" className="flex flex-wrap items-center gap-1 text-xs">
          {path.map((crumb, i) => (
            <span key={crumb.id} className="flex min-w-0 items-center gap-1">
              {i > 0 && <span aria-hidden className="text-muted">›</span>}
              <button
                type="button"
                disabled={i === path.length - 1}
                onClick={() => setPath(path.slice(0, i + 1))}
                className="max-w-48 truncate rounded px-1 py-0.5 text-muted enabled:hover:bg-raised disabled:font-medium disabled:text-text"
              >
                {crumb.name}
              </button>
            </span>
          ))}
        </nav>
        <div className="h-64 overflow-y-auto rounded-md border border-line">
          {error ? (
            <div className="p-3">
              <LoadError what="폴더 목록을" error={error} onRetry={() => setRevision((n) => n + 1)} />
            </div>
          ) : !shown ? (
            <div className="p-3">
              <Empty>불러오는 중…</Empty>
            </div>
          ) : shown.length === 0 ? (
            <div className="p-3">
              <Empty>하위 폴더가 없습니다.</Empty>
            </div>
          ) : (
            <ul className="divide-y divide-line">
              {shown.map((folder) => (
                <li key={folder.id}>
                  <button
                    type="button"
                    onClick={() => setPath([...path, { id: folder.id, name: folder.name }])}
                    className="flex w-full items-center gap-2.5 px-3 py-2 text-left text-xs hover:bg-raised"
                  >
                    <FolderIcon className="text-shell" />
                    <span className="min-w-0 flex-1 truncate">{folder.name}</span>
                    <span aria-hidden className="text-muted">›</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
        <div className="flex justify-end gap-2 text-xs">
          <button type="button" onClick={onClose} className={BUTTON}>
            취소
          </button>
          <button type="button" disabled={here.id === current} onClick={() => onPick(here.id)} className={PRIMARY}>
            여기로 이동
          </button>
        </div>
      </div>
    </dialog>
  );
}
