import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import { crumbsOf } from "../paths";
import type { BrowseResponse } from "../types";
import { FolderIcon } from "./Icons";

interface Props {
  nodeId: string;
  /** Folder to start in; the server's own choice (its home folder) when omitted. */
  initialPath?: string;
  /** The folder that is chosen already. */
  selectedPath?: string;
  /** `isGit` is undefined when the server has not said. */
  onSelect: (path: string, isGit?: boolean) => void;
}

/** Walks the folders of any server. Give it a `key` per server. */
export function FolderBrowser({ nodeId, initialPath, selectedPath, onSelect }: Props) {
  const [wanted, setWanted] = useState<{ path?: string }>({ path: initialPath });
  // Stays visible while the next folder loads.
  const [shown, setShown] = useState<BrowseResponse>();
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const list = useRef<HTMLUListElement>(null);
  const gitFolders = useRef(new Map<string, boolean>());

  useEffect(() => {
    let stale = false;
    setLoading(true);
    setError("");
    api.browse(nodeId, wanted.path).then(
      (found) => {
        if (stale) return;
        for (const entry of found.entries) gitFolders.current.set(entry.path, entry.is_git);
        // The clicked folder is about to go away; keep its keyboard focus here.
        if (list.current?.contains(document.activeElement)) list.current.focus({ preventScroll: true });
        list.current?.scrollTo(0, 0);
        setShown(found);
        setLoading(false);
      },
      (e: Error) => {
        if (stale) return;
        setError(e.message);
        setLoading(false);
      },
    );
    return () => {
      stale = true;
    };
  }, [nodeId, wanted]);

  const open = (path: string) => setWanted({ path });
  const current = shown?.current_path;
  const crumbs = crumbsOf(current ?? "");
  const chosen = current !== undefined && current === selectedPath;

  return (
    <div className="overflow-hidden rounded-lg border border-line bg-ink" aria-busy={loading}>
      <div className="flex items-start gap-2 border-b border-line p-2">
        <button
          type="button"
          disabled={!shown?.parent_path}
          onClick={() => open(shown!.parent_path!)}
          className="shrink-0 rounded-md border border-line px-2 text-xs leading-6 hover:bg-line disabled:opacity-40"
        >
          ↑ 상위 폴더
        </button>
        <nav
          aria-label="현재 경로"
          className="flex max-h-13 min-w-0 flex-1 flex-wrap items-center overflow-y-auto font-mono text-xs leading-6"
        >
          {crumbs.map((crumb, i) => (
            <span key={crumb.path} className="flex max-w-full items-center">
              {i > 1 && <span className="text-muted">/</span>}
              <button
                type="button"
                aria-current={i === crumbs.length - 1 ? "location" : undefined}
                onClick={() => open(crumb.path)}
                className="truncate rounded px-1 text-muted hover:bg-line hover:text-text aria-[current]:text-text"
              >
                {crumb.name}
              </button>
            </span>
          ))}
        </nav>
      </div>

      {error && (
        <div role="alert" className="flex items-center gap-3 border-b border-line px-3 py-2 text-xs">
          <p className="selectable min-w-0 flex-1 break-words text-danger">
            폴더를 열지 못했습니다: {error}
          </p>
          <button
            type="button"
            onClick={() => setWanted({ ...wanted })}
            className="shrink-0 rounded-md border border-line px-2 leading-6 hover:bg-line"
          >
            다시 시도
          </button>
        </div>
      )}

      <ul
        ref={list}
        tabIndex={-1}
        aria-label="하위 폴더"
        className={`h-44 overflow-y-auto p-1 outline-none ${loading && shown ? "opacity-60" : ""}`}
      >
        {shown?.entries.map((entry) => (
          <li key={entry.path}>
            <button
              type="button"
              title={entry.path}
              onClick={() => open(entry.path)}
              className="flex w-full items-center gap-2 rounded-md px-2 py-1 text-left hover:bg-line"
            >
              <FolderIcon className="text-muted" />
              <span className="min-w-0 truncate">{entry.name}</span>
              {entry.is_git && <GitBadge />}
              <span aria-hidden className="ml-auto text-muted">
                ›
              </span>
            </button>
          </li>
        ))}
        {!shown && loading && <li className="px-2 py-1 text-muted">폴더를 불러오는 중…</li>}
        {shown?.entries.length === 0 && (
          <li className="px-2 py-1 text-muted">하위 폴더가 없습니다.</li>
        )}
      </ul>

      <div className="flex items-center gap-3 border-t border-line p-2">
        <span className="min-w-0 flex-1 truncate font-mono text-xs text-muted" title={current}>
          {current}
        </span>
        <button
          type="button"
          // While loading, the folder on screen is not the one that was asked for.
          disabled={current === undefined || loading || chosen}
          onClick={() => onSelect(current!, gitFolders.current.get(current!))}
          className="shrink-0 rounded-md bg-shell-deep px-3 py-1 font-semibold disabled:opacity-40"
        >
          {chosen ? "✓ 선택됨" : "이 폴더 선택"}
        </button>
      </div>
    </div>
  );
}

export function GitBadge() {
  return (
    <span className="shrink-0 rounded-sm border border-shell/45 px-1 font-mono text-[10px] leading-4 font-semibold text-shell">
      Git
    </span>
  );
}
