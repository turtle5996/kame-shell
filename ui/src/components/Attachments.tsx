import { useEffect, useRef, useState, type DragEvent, type ReactNode } from "react";
import { api } from "../api";
import { downloadFile } from "../finder";
import type { Attachment } from "../types";
import { isImage, type PendingFile } from "../useAttachments";
import { DownloadIcon } from "./Icons";
import { ImageLightboxModal } from "./ImageViewer";
import { formatSize } from "./SettingsParts";

/** Type of a thumbnail that is dragged to another place among its own. */
const KAME_IMAGE = "application/x-kame-image";

/** In the corner of an image: the number it is mentioned by. */
function ImageNumber({ number }: { number: number }) {
  return <span className="image-number">#{number}</span>;
}

interface PendingFilesProps {
  files: PendingFile[];
  /** The number of every image by its key. */
  numbers: ReadonlyMap<number, number>;
  /** The images that the text mentions. */
  mentioned: ReadonlySet<number>;
  onRemove: (key: number) => void;
  onMove: (key: number, target: number, after: boolean) => void;
  /** Mentions an image in the text again. */
  onMention: (key: number) => void;
}

/** Chips above the input for the files that go with the next message. Images can be reordered. */
export function PendingFiles({ files, numbers, mentioned, onRemove, onMove, onMention }: PendingFilesProps) {
  const [dragged, setDragged] = useState<number>();
  const [target, setTarget] = useState<{ key: number; after: boolean }>();
  const end = () => {
    setDragged(undefined);
    setTarget(undefined);
  };
  const sideOf = (e: DragEvent<HTMLElement>) => {
    const { left, width } = e.currentTarget.getBoundingClientRect();
    return e.clientX > left + width / 2;
  };
  return (
    <ul aria-label="첨부할 파일" className="flex max-h-32 flex-wrap gap-2 overflow-y-auto">
      {files.map(({ key, name, image, uploaded }) => {
        const number = numbers.get(key);
        const side = target?.key === key && dragged !== key ? (target.after ? "after" : "before") : undefined;
        return (
          <li
            key={key}
            draggable={image}
            title={image ? "끌어서 순서 변경" : undefined}
            data-drop={side}
            onDragStart={(e) => {
              e.dataTransfer.setData(KAME_IMAGE, String(key));
              e.dataTransfer.effectAllowed = "move";
              setDragged(key);
            }}
            onDragEnd={end}
            onDragOver={(e) => {
              if (dragged === undefined || !image) return;
              e.preventDefault();
              e.dataTransfer.dropEffect = "move";
              const after = sideOf(e);
              if (target?.key !== key || target.after !== after) setTarget({ key, after });
            }}
            onDragLeave={(e) => {
              if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setTarget(undefined);
            }}
            onDrop={(e) => {
              if (dragged === undefined || !image) return;
              e.preventDefault();
              onMove(dragged, key, sideOf(e));
              end();
            }}
            className={`pending-file flex max-w-56 items-center gap-2 rounded-lg border border-line bg-raised p-1.5 ${
              image ? "cursor-grab" : ""
            } ${dragged === key ? "opacity-40" : ""}`}
          >
            <span className="relative grid size-9 shrink-0 place-items-center">
              {!uploaded ? (
                <span className="size-4 animate-spin rounded-full border-2 border-line border-t-shell" />
              ) : image ? (
                <img
                  src={api.attachmentUrl(uploaded.id)}
                  alt=""
                  loading="lazy"
                  decoding="async"
                  draggable={false}
                  className="size-9 rounded object-cover"
                />
              ) : (
                <span aria-hidden className="text-base">
                  📄
                </span>
              )}
              {number !== undefined && <ImageNumber number={number} />}
            </span>
            <span className="min-w-0 flex-1 text-xs">
              <span className="block truncate" title={name}>
                {name}
              </span>
              <span className="flex items-center gap-1.5 text-muted">
                <span className="truncate">{uploaded ? formatSize(uploaded.size_bytes) : "업로드 중…"}</span>
                {number !== undefined && !mentioned.has(key) && (
                  <button
                    type="button"
                    onClick={() => onMention(key)}
                    aria-label={`이미지 #${number} 본문에 넣기`}
                    title="커서 위치에 다시 넣기"
                    className="shrink-0 rounded px-1 text-shell hover:bg-line"
                  >
                    + #{number}
                  </button>
                )}
              </span>
            </span>
            <button
              type="button"
              onClick={() => onRemove(key)}
              aria-label={`${name} 첨부 취소`}
              className="grid size-6 shrink-0 place-items-center rounded text-muted hover:bg-line hover:text-text"
            >
              ×
            </button>
          </li>
        );
      })}
    </ul>
  );
}

interface MessageFilesProps {
  files: Attachment[];
  /** Shows the numbers that the text mentions the images by. */
  numbered: boolean;
  onOpen: (image: Attachment) => void;
}

/** The files of a message that was sent. */
export function MessageFiles({ files, numbered, onOpen }: MessageFilesProps) {
  // Images the server no longer has are listed like any other file.
  const [broken, setBroken] = useState<string[]>([]);
  const images = files.filter((file) => isImage(file.mime_type));
  return (
    <div className="flex flex-wrap items-end gap-2">
      {files.map((file) => {
        const number = numbered && images.includes(file) && <ImageNumber number={images.indexOf(file) + 1} />;
        return images.includes(file) && !broken.includes(file.id) ? (
          <button
            key={file.id}
            type="button"
            onClick={() => onOpen(file)}
            title={`${file.name} · 크게 보기`}
            className="relative max-w-full rounded-lg"
          >
            <img
              src={api.attachmentUrl(file.id)}
              alt={file.name}
              loading="lazy"
              decoding="async"
              draggable={false}
              onError={() => setBroken((all) => [...all, file.id])}
              className="max-h-48 max-w-full rounded-lg border border-line"
            />
            {number}
          </button>
        ) : (
          <span
            key={file.id}
            title={file.name}
            className="relative flex max-w-full items-center gap-2 rounded-lg border border-line bg-panel px-3 py-1.5"
          >
            <span aria-hidden>📄</span>
            <span className="min-w-0 truncate">{file.name}</span>
            <span className="shrink-0 text-xs text-muted">{formatSize(file.size_bytes)}</span>
            {number}
          </span>
        );
      })}
    </div>
  );
}

/** An attached image opened in the zoomable lightbox viewer. */
export function ImageLightbox({ image, onClose }: { image: Attachment; onClose: () => void }) {
  const url = api.attachmentUrl(image.id);
  return <ImageLightboxModal src={url} label={image.name} downloadUrl={url} downloadName={image.name} onClose={onClose} />;
}

/** Shown in the window itself: the desktop WebView opens no new ones. */
export function Lightbox(props: {
  label: string;
  downloadUrl?: string;
  downloadName?: string;
  onClose: () => void;
  children: ReactNode;
}) {
  const { label, downloadUrl, downloadName, onClose, children } = props;
  const dialog = useRef<HTMLDialogElement>(null);
  const [status, setStatus] = useState<"idle" | "saving" | "saved" | "error">("idle");
  useEffect(() => {
    const el = dialog.current!;
    if (!el.open) el.showModal();
  }, []);
  const save = async () => {
    if (!downloadUrl || status === "saving") return;
    setStatus("saving");
    try {
      await downloadFile(downloadUrl, downloadName || label || "image");
      setStatus("saved");
      setTimeout(() => setStatus("idle"), 2000);
    } catch {
      setStatus("error");
      setTimeout(() => setStatus("idle"), 2500);
    }
  };
  return (
    <dialog
      ref={dialog}
      aria-label={label}
      className="lightbox"
      onClick={onClose}
      onClose={onClose}
      onKeyDown={(e) => {
        // This Escape must not leave the workspace as well.
        e.stopPropagation();
        if (e.key !== "Escape") return;
        e.preventDefault();
        onClose();
      }}
    >
      {children}
      {downloadUrl && (
        <button
          type="button"
          aria-label="다운로드"
          title="다운로드 폴더에 저장"
          className="lightbox-download"
          onClick={(e) => {
            e.stopPropagation();
            void save();
          }}
        >
          <DownloadIcon size={14} />
          <span>
            {status === "saving" ? "저장 중…" : status === "saved" ? "저장됨" : status === "error" ? "실패" : "다운로드"}
          </span>
        </button>
      )}
      <button type="button" aria-label="닫기" className="lightbox-close">
        ×
      </button>
    </dialog>
  );
}
