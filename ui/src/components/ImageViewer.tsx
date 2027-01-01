import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { downloadFile } from "../finder";
import {
  clampScale,
  computeFitScale,
  IMAGE_ZOOM_STEP as ZOOM_STEP,
  MAX_IMAGE_SCALE as MAX_SCALE,
  MIN_IMAGE_SCALE as MIN_SCALE,
  zoomOffsetForFocal,
} from "../imageZoom";
import { DownloadIcon } from "./Icons";

interface ZoomableImageProps {
  src: string;
  alt: string;
  /** Extra info shown in the bottom bar (e.g. file size). */
  metaSuffix?: string;
  /** Padding around the fitted image in pixels. */
  padding?: number;
  /** Called when clicking empty backdrop (not the image, and not after a drag). */
  onBackdropClick?: () => void;
  /** Extra controls rendered at the right side of the toolbar. */
  toolbarExtra?: ReactNode;
  /** Layout variant: full-screen lightbox or inline tab pane. */
  variant?: "lightbox" | "pane";
}

/** Interactive image viewer with fit-to-screen default, wheel/button zoom, and drag-to-pan. */
export function ZoomableImage({
  src,
  alt,
  metaSuffix,
  padding = 32,
  onBackdropClick,
  toolbarExtra,
  variant = "pane",
}: ZoomableImageProps) {
  const stageRef = useRef<HTMLDivElement>(null);
  const imgRef = useRef<HTMLImageElement>(null);
  const [stage, setStage] = useState({ w: 0, h: 0 });
  const [natural, setNatural] = useState<{ w: number; h: number } | null>(null);
  const [mode, setMode] = useState<"fit" | "custom">("fit");
  const [customScale, setCustomScale] = useState(1);
  const [offset, setOffset] = useState({ x: 0, y: 0 });
  const [dragging, setDragging] = useState(false);

  const dragRef = useRef<{
    pointerId: number;
    startX: number;
    startY: number;
    originX: number;
    originY: number;
    moved: boolean;
  } | null>(null);
  const suppressClickRef = useRef(false);

  // Reset view when image source changes.
  useEffect(() => {
    // One that is already here may have loaded before this runs.
    const img = imgRef.current;
    setNatural(img?.complete && img.naturalWidth > 0 ? { w: img.naturalWidth, h: img.naturalHeight } : null);
    setMode("fit");
    setCustomScale(1);
    setOffset({ x: 0, y: 0 });
  }, [src]);

  // Measure available stage size so fit-to-screen stays accurate on resize.
  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const update = () => {
      const w = el.clientWidth;
      const h = el.clientHeight;
      setStage((prev) => (prev.w === w && prev.h === h ? prev : { w, h }));
    };
    update();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(update);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const fitScale = computeFitScale(natural, stage, padding);
  const effectiveScale = mode === "fit" ? fitScale : customScale;
  const effectiveOffset = mode === "fit" ? { x: 0, y: 0 } : offset;

  const stateRef = useRef({ effectiveScale, effectiveOffset, fitScale, mode });
  stateRef.current = { effectiveScale, effectiveOffset, fitScale, mode };

  const zoomTo = useCallback((nextRaw: number, focal?: { clientX: number; clientY: number }) => {
    const next = clampScale(nextRaw);
    const { effectiveScale: prevScale, effectiveOffset: prevOffset } = stateRef.current;
    if (focal && stageRef.current) {
      const rect = stageRef.current.getBoundingClientRect();
      setOffset(
        zoomOffsetForFocal(prevScale, next, prevOffset, {
          x: focal.clientX - (rect.left + rect.width / 2),
          y: focal.clientY - (rect.top + rect.height / 2),
        }),
      );
    } else {
      setOffset(zoomOffsetForFocal(prevScale, next, prevOffset));
    }
    setMode("custom");
    setCustomScale(next);
  }, []);

  const resetFit = useCallback(() => {
    setMode("fit");
    setOffset({ x: 0, y: 0 });
  }, []);

  const setActualSize = useCallback(() => {
    setMode("custom");
    setCustomScale(1);
    setOffset({ x: 0, y: 0 });
  }, []);

  const zoomIn = useCallback(() => {
    zoomTo(stateRef.current.effectiveScale * ZOOM_STEP);
  }, [zoomTo]);

  const zoomOut = useCallback(() => {
    zoomTo(stateRef.current.effectiveScale / ZOOM_STEP);
  }, [zoomTo]);

  // Non-passive wheel listener for smooth zoom toward pointer.
  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      e.stopPropagation();
      const sensitivity = e.ctrlKey ? 0.01 : 0.0025;
      const factor = Math.min(1.4, Math.max(0.7, Math.exp(-e.deltaY * sensitivity)));
      zoomTo(stateRef.current.effectiveScale * factor, { clientX: e.clientX, clientY: e.clientY });
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [zoomTo]);

  // Keyboard shortcuts when used as lightbox.
  useEffect(() => {
    if (variant !== "lightbox") return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      if (e.key === "+" || e.key === "=") {
        e.preventDefault();
        zoomIn();
      } else if (e.key === "-" || e.key === "_") {
        e.preventDefault();
        zoomOut();
      } else if (e.key === "0") {
        e.preventDefault();
        resetFit();
      } else if (e.key === "1") {
        e.preventDefault();
        setActualSize();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [variant, zoomIn, zoomOut, resetFit, setActualSize]);

  const canPan =
    natural !== null &&
    stage.w > 0 &&
    stage.h > 0 &&
    (natural.w * effectiveScale > stage.w - 4 || natural.h * effectiveScale > stage.h - 4 || mode === "custom");

  const handlePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    if ((e.target as HTMLElement).closest("button")) return;
    // Only start dragging when pressing on the image itself or when zoomed/panned.
    const onImg = (e.target as HTMLElement).tagName === "IMG";
    if (!onImg && !canPan) return;
    if (onImg) e.preventDefault();
    dragRef.current = {
      pointerId: e.pointerId,
      startX: e.clientX,
      startY: e.clientY,
      originX: effectiveOffset.x,
      originY: effectiveOffset.y,
      moved: false,
    };
    e.currentTarget.setPointerCapture?.(e.pointerId);
  };

  const handlePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    const dx = e.clientX - drag.startX;
    const dy = e.clientY - drag.startY;
    if (!drag.moved && Math.hypot(dx, dy) > 3) {
      drag.moved = true;
      setDragging(true);
      if (stateRef.current.mode === "fit") {
        setMode("custom");
        setCustomScale(stateRef.current.fitScale);
      }
    }
    if (drag.moved) {
      setOffset({ x: drag.originX + dx, y: drag.originY + dy });
    }
  };

  const endDrag = (e: React.PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (!drag || drag.pointerId !== e.pointerId) return;
    if (drag.moved) {
      suppressClickRef.current = true;
      setTimeout(() => {
        suppressClickRef.current = false;
      }, 0);
    }
    dragRef.current = null;
    setDragging(false);
    if (e.currentTarget.hasPointerCapture?.(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
  };

  const handleDoubleClick = (e: React.MouseEvent<HTMLImageElement>) => {
    e.stopPropagation();
    if (mode === "fit" || Math.abs(effectiveScale - fitScale) < 0.01) {
      const target = fitScale >= 0.99 ? 2 : 1;
      zoomTo(target, { clientX: e.clientX, clientY: e.clientY });
    } else {
      resetFit();
    }
  };

  const handleStageClick = (e: React.MouseEvent<HTMLDivElement>) => {
    if (suppressClickRef.current) return;
    if (e.target === stageRef.current) {
      onBackdropClick?.();
    }
  };

  const hasMeasuredLayout = natural !== null && stage.w > 0 && stage.h > 0;
  const percent = Math.round(effectiveScale * 100);
  const isFit = mode === "fit";
  const isActual = !isFit && Math.abs(effectiveScale - 1) < 0.005;

  const imgStyle: React.CSSProperties = hasMeasuredLayout
    ? {
        width: natural.w,
        height: natural.h,
        maxWidth: "none",
        maxHeight: "none",
        transform: `translate3d(${effectiveOffset.x}px, ${effectiveOffset.y}px, 0) scale(${effectiveScale})`,
        transformOrigin: "center center",
      }
    : mode === "custom"
      ? {
          transform: `translate3d(${effectiveOffset.x}px, ${effectiveOffset.y}px, 0) scale(${effectiveScale})`,
          transformOrigin: "center center",
        }
      : {};

  const toolbar = (
    <div
      className={
        variant === "lightbox"
          ? "pointer-events-auto flex flex-wrap items-center justify-center gap-1.5 rounded-xl border border-line bg-ink/90 px-3 py-1.5 text-xs text-text shadow-lg backdrop-blur"
          : "flex items-center gap-2 border-t border-line px-4 py-1.5 text-xs text-muted"
      }
      onClick={(e) => e.stopPropagation()}
    >
      <span className={variant === "pane" ? "min-w-0 flex-1 truncate" : "mr-1 text-muted"}>
        {natural ? `${natural.w} × ${natural.h}` : "이미지"}
        {metaSuffix ? ` · ${metaSuffix}` : ""}
      </span>
      <div className="flex items-center gap-1">
        <button
          type="button"
          aria-label="축소"
          title="축소 (-)"
          onClick={zoomOut}
          disabled={effectiveScale <= MIN_SCALE + 0.001}
          className="h-6 w-6 rounded-md border border-line bg-raised/70 text-text hover:bg-raised disabled:opacity-40"
        >
          −
        </button>
        <button
          type="button"
          onClick={resetFit}
          title="화면 맞춤으로 초기화 (0)"
          className="min-w-[3.25rem] rounded-md px-1.5 py-0.5 text-center tabular-nums text-text hover:bg-raised"
        >
          {percent}%
        </button>
        <button
          type="button"
          aria-label="확대"
          title="확대 (+)"
          onClick={zoomIn}
          disabled={effectiveScale >= MAX_SCALE - 0.001}
          className="h-6 w-6 rounded-md border border-line bg-raised/70 text-text hover:bg-raised disabled:opacity-40"
        >
          +
        </button>
      </div>
      <button
        type="button"
        onClick={resetFit}
        aria-pressed={isFit}
        title="화면에 맞추기 (0)"
        className={`shrink-0 rounded-md border px-2 py-0.5 ${
          isFit ? "border-accent/60 bg-accent/15 text-text" : "border-line text-text hover:bg-raised"
        }`}
      >
        화면 맞춤
      </button>
      <button
        type="button"
        onClick={setActualSize}
        aria-pressed={isActual}
        title="원본 크기로 보기 (1)"
        className={`shrink-0 rounded-md border px-2 py-0.5 ${
          isActual ? "border-accent/60 bg-accent/15 text-text" : "border-line text-text hover:bg-raised"
        }`}
      >
        100%
      </button>
      {toolbarExtra}
    </div>
  );

  return (
    <div className="relative flex min-h-0 flex-1 flex-col overflow-hidden">
      <div
        ref={stageRef}
        onClick={handleStageClick}
        onPointerDown={handlePointerDown}
        onPointerMove={handlePointerMove}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
        className={`relative flex min-h-0 flex-1 items-center justify-center overflow-hidden select-none ${
          variant === "pane"
            ? "bg-[radial-gradient(circle,rgba(255,255,255,0.06)_1px,transparent_1px)] bg-[length:16px_16px]"
            : ""
        } ${dragging ? "cursor-grabbing" : canPan ? "cursor-grab" : ""}`}
      >
        <img
          ref={imgRef}
          src={src}
          alt={alt}
          decoding="async"
          draggable={false}
          onLoad={(e) => setNatural({ w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })}
          onDoubleClick={handleDoubleClick}
          onClick={(e) => e.stopPropagation()}
          style={imgStyle}
          className={`lightbox-checker rounded border border-line/60 shadow-lg ${
            hasMeasuredLayout ? "shrink-0" : "max-h-full max-w-full object-contain"
          }`}
        />
      </div>

      {variant === "lightbox" ? (
        <div className="pointer-events-none fixed right-0 bottom-4 left-0 flex justify-center px-4">{toolbar}</div>
      ) : (
        toolbar
      )}
    </div>
  );
}

const DOWNLOAD_TEXT = { idle: "다운로드", saving: "저장 중…", saved: "저장됨", error: "실패" };

/** Saves what a viewer shows, with the text of the button for it. */
export function useDownload(url: string | undefined, name: string) {
  const [status, setStatus] = useState<keyof typeof DOWNLOAD_TEXT>("idle");
  const save = async () => {
    if (!url || status === "saving") return;
    setStatus("saving");
    try {
      await downloadFile(url, name);
      setStatus("saved");
      setTimeout(() => setStatus("idle"), 2000);
    } catch {
      setStatus("error");
      setTimeout(() => setStatus("idle"), 2500);
    }
  };
  return { save, text: DOWNLOAD_TEXT[status] };
}

/** Full-screen modal viewer for chat/markdown images with zoom, pan, fit, and download. */
export function ImageLightboxModal({
  src,
  label,
  downloadUrl,
  downloadName,
  onClose,
}: {
  src: string;
  label: string;
  downloadUrl?: string;
  downloadName?: string;
  onClose: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const download = useDownload(downloadUrl, downloadName || label || "image");

  useEffect(() => {
    const el = dialog.current;
    if (el && !el.open) el.showModal();
  }, []);

  return (
    <dialog
      ref={dialog}
      aria-label={label}
      className="lightbox-viewer"
      onClose={onClose}
      onKeyDown={(e) => {
        // This Escape must not leave the workspace as well.
        e.stopPropagation();
        if (e.key !== "Escape") return;
        e.preventDefault();
        onClose();
      }}
    >
      <div className="flex h-full w-full flex-col">
        <div className="pointer-events-none fixed top-3 right-3 left-3 z-10 flex items-center justify-between gap-3">
          <span
            title={label}
            className="pointer-events-auto max-w-[50vw] truncate rounded-lg border border-line bg-ink/85 px-2.5 py-1 text-xs text-text backdrop-blur"
          >
            {label}
          </span>
          <div className="pointer-events-auto flex items-center gap-2">
            {downloadUrl && (
              <button
                type="button"
                aria-label="다운로드"
                title="다운로드 폴더에 저장"
                className="inline-flex h-8 items-center gap-1.5 rounded-lg border border-line bg-raised/90 px-2.5 text-xs text-text backdrop-blur hover:bg-raised"
                onClick={() => void download.save()}
              >
                <DownloadIcon size={14} />
                <span>{download.text}</span>
              </button>
            )}
            <button
              type="button"
              aria-label="닫기"
              title="닫기 (Esc)"
              onClick={onClose}
              className="flex h-8 w-8 items-center justify-center rounded-lg border border-line bg-raised/90 text-lg text-text backdrop-blur hover:bg-raised"
            >
              ×
            </button>
          </div>
        </div>

        <ZoomableImage src={src} alt={label} padding={56} onBackdropClick={onClose} variant="lightbox" />
      </div>
    </dialog>
  );
}
