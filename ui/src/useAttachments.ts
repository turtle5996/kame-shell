import { useRef, useState, type ClipboardEvent, type DragEvent } from "react";
import { api } from "./api";
import { moveFile } from "./imagePills";
import type { Attachment } from "./types";

export const isImage = (mimeType: string) => mimeType.startsWith("image/");

/** A file picked for the next message; `uploaded` is missing while it is on its way. */
export interface PendingFile {
  key: number;
  name: string;
  /** Images are numbered in their order, and can be mentioned in the text. */
  image: boolean;
  uploaded?: Attachment;
}

let nextKey = 0;

/** Type of an entry dragged from the file tree; its data is the path within the project. */
export const KAME_FILE = "application/x-kame-file";

/** An entry of the file tree is mentioned in the message, a file of this computer is attached. */
const accepts = (e: DragEvent) =>
  e.dataTransfer.types.includes(KAME_FILE) || e.dataTransfer.types.includes("Files");

/** The files waiting to be sent with the next message, and the ways to add them. */
export function useAttachments() {
  const [files, setFiles] = useState<PendingFile[]>([]);
  const [error, setError] = useState("");
  const [dragging, setDragging] = useState(false);
  /** Writes a path into the message; set by the composer, which owns the text. */
  const mention = useRef<((path: string) => void) | null>(null);
  /** Mentions new images in the message; set by the composer as well. */
  const mentionImages = useRef<((keys: number[]) => void) | null>(null);
  const entered = useRef<EventTarget | null>(null);

  const remove = (key: number) => setFiles((all) => all.filter((f) => f.key !== key));

  /** Puts a file right before or after another one. */
  const move = (key: number, target: number, after: boolean) =>
    setFiles((all) => moveFile(all, key, target, after));

  const upload = async (key: number, file: File) => {
    try {
      const uploaded = await api.uploadAttachment(file);
      setFiles((all) => all.map((f) => (f.key === key ? { ...f, uploaded, image: isImage(uploaded.mime_type) } : f)));
    } catch (e) {
      remove(key);
      setError((e as Error).message);
    }
  };

  const add = (picked: Iterable<File>) => {
    // Copied now: a file input empties its list as soon as it is reset.
    const added = [...picked].map((file) => ({ key: nextKey++, file, image: isImage(file.type) }));
    if (added.length === 0) return;
    setError("");
    setFiles((all) => [...all, ...added.map(({ key, file, image }) => ({ key, name: file.name, image }))]);
    const images = added.filter((f) => f.image).map((f) => f.key);
    if (images.length > 0) mentionImages.current?.(images);
    added.forEach(({ key, file }) => void upload(key, file));
  };

  const clear = () => {
    setFiles([]);
    setError("");
  };

  const onPaste = (e: ClipboardEvent) => {
    const { files: pasted, types } = e.clipboardData;
    // Office apps add a picture of the copied text; the text itself is what is wanted.
    const richText = types.includes("text/plain") && types.includes("text/html");
    if (pasted.length === 0 || richText) return;
    e.preventDefault();
    add(pasted);
  };

  const dropZone = {
    onDragEnter: (e: DragEvent) => {
      if (!accepts(e)) return;
      e.preventDefault();
      entered.current = e.target;
      setDragging(true);
    },
    onDragOver: (e: DragEvent) => {
      if (!accepts(e)) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = "copy";
    },
    onDragLeave: (e: DragEvent) => {
      // Moving between children enters the next one before leaving the last.
      if (e.target === entered.current) setDragging(false);
    },
    onDrop: (e: DragEvent) => {
      if (!accepts(e)) return;
      e.preventDefault();
      setDragging(false);
      const path = e.dataTransfer.getData(KAME_FILE);
      if (path) mention.current?.(path);
      else add(e.dataTransfer.files);
    },
  };

  return {
    files,
    error,
    dragging,
    uploading: files.some((f) => !f.uploaded),
    add,
    remove,
    move,
    clear,
    onPaste,
    mention,
    mentionImages,
    dropZone,
  };
}
