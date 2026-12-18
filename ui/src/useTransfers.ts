import { useCallback, useEffect, useMemo, useState } from "react";
import { api, onEvent, type Link } from "./api";
import type { CreateTransferRequest, FileTransfer, TransferProgress } from "./types";

export type Transfers = ReturnType<typeof useTransfers>;

const ended = (t: FileTransfer) => t.status === "completed" || t.status === "failed";

/** An answer may arrive after the event that says how the transfer ended. */
const upsert = (all: FileTransfer[], next: FileTransfer) => {
  const known = all.find((t) => t.id === next.id);
  if (!known) return [next, ...all];
  if (ended(known) && !ended(next)) return all;
  return all.map((t) => (t === known ? next : t));
};

const newestFirst = (all: FileTransfer[]) =>
  [...all].sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at));

/** Files sent between servers, from any client. */
export function useTransfers(link: Link) {
  /** Undefined until the server has answered. */
  const [list, setList] = useState<FileTransfer[]>();
  const [progress, setProgress] = useState<Record<string, TransferProgress>>({});
  /** Why transfers failed; the history itself does not say. */
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [error, setError] = useState("");

  const reload = useCallback(
    () =>
      api.transfers().then(
        (all) => {
          setList(newestFirst(all ?? []));
          setError("");
        },
        (e: Error) => setError(e.message),
      ),
    [],
  );

  useEffect(() => {
    if (link !== "online") return;
    void reload();
    const finish = (id: string) =>
      setProgress(({ [id]: _, ...others }) => others);
    return onEvent((event) => {
      if (event.type === "transfer.progress") {
        setProgress((all) => ({ ...all, [event.data.id]: event.data }));
      } else if (event.type === "transfer.done") {
        finish(event.data.id);
        setList((all) => upsert(all ?? [], event.data));
      } else if (event.type === "transfer.failed") {
        const { id, error: reason } = event.data;
        finish(id);
        setErrors((all) => ({ ...all, [id]: reason }));
        // The event does not say which file it was, so the list is loaded again.
        void reload();
      }
    });
  }, [link, reload]);

  const send = useCallback(async (request: CreateTransferRequest) => {
    const transfer = await api.createTransfer(request);
    setList((all) => upsert(all ?? [], transfer));
    return transfer;
  }, []);

  return useMemo(
    () => ({ list, progress, errors, error, reload, send }),
    [list, progress, errors, error, reload, send],
  );
}
