import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import {
  BoundedCache,
  formatFileSize,
  formatMailDate,
  formatSender,
  isPreviewableImageMime,
  splitLinks,
  stripAiWarning,
} from "../google";
import type { GoogleMail, GoogleMailAttachment } from "../types";
import { BlobDownload } from "./BlobDownload";
import { ArchiveIcon, InboxIcon, RestoreIcon, StarIcon, TrashIcon } from "./Icons";
import { EmptyTrashBar, SelectionBar, toggled } from "./GoogleSelection";
import { ImageLightboxModal } from "./ImageViewer";
import { MailHtml } from "./MailHtml";
import { openExternal } from "./Markdown";
import { BUTTON, Empty, LoadError } from "./SettingsParts";
import { SplitPane } from "./SplitPane";

const MAIL_FILTERS = [
  { id: "unread", label: "안 읽음", query: undefined },
  { id: "inbox", label: "받은편지함", query: "in:inbox" },
  { id: "starred", label: "별표", query: "is:starred" },
  { id: "archive", label: "보관함", query: "-in:inbox -in:trash -in:spam -in:sent -in:draft" },
  { id: "trash", label: "휴지통", query: "in:trash" },
] as const;

const CACHE_LIMIT = 20;
const LIST_CACHE_TTL_MS = 60_000;
const DETAIL_CACHE_TTL_MS = 5 * 60_000;

interface MailPaneProps {
  online: boolean;
  canModify: boolean;
  canDelete: boolean;
  onOpenSettings: () => void;
}

type MailPatch = {
  starred?: boolean;
  unread?: boolean;
  archive?: boolean;
  trash?: boolean;
};

export function MailPane({ online, canModify, canDelete, onOpenSettings }: MailPaneProps) {
  const [preset, setPreset] = useState<(typeof MAIL_FILTERS)[number]["id"] | "custom">("unread");
  const [searchInput, setSearchInput] = useState("");
  const [customQuery, setCustomQuery] = useState("");
  const [mails, setMails] = useState<GoogleMail[]>();
  const [listLoading, setListLoading] = useState(false);
  const [listError, setListError] = useState("");
  const [actionError, setActionError] = useState("");
  const [busyId, setBusyId] = useState<string>();
  const [selectedId, setSelectedId] = useState<string>();
  const [detail, setDetail] = useState<{ mail: GoogleMail; fallbackText: string }>();
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState("");
  const [resizing, setResizing] = useState(false);
  const [revision, setRevision] = useState(0);
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const [bulkBusy, setBulkBusy] = useState(false);
  const selectedRef = useRef(selectedId);
  selectedRef.current = selectedId;
  const detailSeq = useRef(0);
  const listCache = useRef(new BoundedCache<GoogleMail[]>(CACHE_LIMIT, LIST_CACHE_TTL_MS));
  const detailCache = useRef(new BoundedCache<{ mail: GoogleMail; fallbackText: string }>(CACHE_LIMIT, DETAIL_CACHE_TTL_MS));
  const prevListKey = useRef<string | undefined>(undefined);
  const reload = () => {
    listCache.current.clear();
    detailCache.current.clear();
    setActionError("");
    setRevision((n) => n + 1);
  };

  const activeQuery =
    preset === "custom"
      ? customQuery
      : MAIL_FILTERS.find((f) => f.id === preset)?.query;
  const listKey = activeQuery === undefined ? "__unread__" : `q:${activeQuery}`;

  useEffect(() => {
    if (!online) return;
    let current = true;
    const cached = listCache.current.get(listKey);
    const switchedKey = prevListKey.current !== listKey;
    prevListKey.current = listKey;
    if (switchedKey) setPicked(new Set());
    if (cached) {
      setMails(cached.value);
      setListError("");
      if (cached.fresh) {
        setListLoading(false);
        return;
      }
    } else if (switchedKey) {
      setMails(undefined);
      setListError("");
    }
    setListLoading(true);
    api
      .google({
        action: "mail",
        limit: 25,
        ...(activeQuery !== undefined && { query: activeQuery }),
      })
      .then(
        (reply) => {
          if (!current) return;
          const loaded = reply.mails ?? [];
          listCache.current.set(listKey, loaded);
          setMails(loaded);
          setListError("");
        },
        (e: Error) => {
          if (current && !cached) setListError(e.message);
        },
      )
      .finally(() => {
        if (current) setListLoading(false);
      });
    return () => {
      current = false;
    };
  }, [online, activeQuery, listKey, revision]);

  const openMail = (mail: GoogleMail) => {
    setSelectedId(mail.id);
    setDetailError("");
    const seq = ++detailSeq.current;
    const cached = detailCache.current.get(mail.id);
    if (cached) {
      setDetail(cached.value);
      setDetailLoading(false);
      if (cached.fresh) return;
    } else {
      setDetailLoading(true);
    }
    api
      .google({ action: "read_mail", id: mail.id })
      .then(
        (reply) => {
          if (detailSeq.current !== seq) return;
          const value = { mail: reply.mails?.[0] ?? mail, fallbackText: stripAiWarning(reply.text) };
          detailCache.current.set(mail.id, value);
          setDetail(value);
          setDetailError("");
        },
        (e: Error) => {
          if (detailSeq.current === seq && !cached) setDetailError(e.message);
        },
      )
      .finally(() => {
        if (detailSeq.current === seq) setDetailLoading(false);
      });
  };

  const applyPatchToMail = (mail: GoogleMail, patch: MailPatch): GoogleMail => ({
    ...mail,
    ...(patch.starred !== undefined && { starred: patch.starred }),
    ...(patch.unread !== undefined && { unread: patch.unread }),
    ...(patch.archive !== undefined && { in_inbox: !patch.archive }),
    ...(patch.trash !== undefined && { trashed: patch.trash, ...(patch.trash && { in_inbox: false }) }),
  });

  const leavesCurrentFilter = (mail: GoogleMail): boolean => {
    if (preset === "unread") return !mail.unread || Boolean(mail.trashed) || mail.in_inbox === false;
    if (preset === "inbox") return Boolean(mail.trashed) || mail.in_inbox === false;
    if (preset === "starred") return !mail.starred || Boolean(mail.trashed);
    if (preset === "archive") return Boolean(mail.trashed) || mail.in_inbox === true;
    if (preset === "trash") return !mail.trashed;
    return Boolean(mail.trashed);
  };

  const modifyMail = async (target: GoogleMail, patch: MailPatch) => {
    if (!online || busyId || bulkBusy) return;
    if (!canModify) {
      setActionError("메일 정리 기능을 사용하려면 계정 설정에서 Google을 다시 연결해 권한을 허용해 주세요.");
      return;
    }
    setActionError("");
    setBusyId(target.id);
    try {
      await api.google({ action: "modify_mail", id: target.id, ...patch });
      listCache.current.clear();
      const updated = applyPatchToMail(target, patch);
      const removed = leavesCurrentFilter(updated);
      setMails((prev) =>
        prev?.flatMap((m) => {
          if (m.id !== target.id) return [m];
          const next = applyPatchToMail(m, patch);
          return leavesCurrentFilter(next) ? [] : [next];
        }),
      );
      if (removed && selectedId === target.id) {
        setSelectedId(undefined);
        setDetail(undefined);
        detailCache.current.delete(target.id);
      } else {
        setDetail((prev) => {
          if (!prev || prev.mail.id !== target.id) return prev;
          const next = { ...prev, mail: applyPatchToMail(prev.mail, patch) };
          detailCache.current.set(target.id, next);
          return next;
        });
      }
    } catch (e) {
      setActionError((e as Error).message);
    } finally {
      setBusyId(undefined);
    }
  };

  // Only what is still listed counts as picked.
  const pickedIds = (mails ?? []).filter((m) => picked.has(m.id)).map((m) => m.id);
  const working = bulkBusy || busyId !== undefined;
  const inTrash = preset === "trash";

  const closeDetail = () => {
    detailSeq.current++;
    setDetailLoading(false);
    setDetailError("");
    setSelectedId(undefined);
    setDetail(undefined);
  };

  /** Runs what changes many mails at once, then asks for the list again. */
  const runBulk = async (action: () => Promise<unknown>, done: () => void) => {
    if (!online || working) return;
    setActionError("");
    setBulkBusy(true);
    try {
      await action();
      listCache.current.clear();
      done();
      setPicked(new Set());
      setRevision((n) => n + 1);
    } catch (e) {
      // Some may have changed all the same.
      reload();
      setActionError((e as Error).message);
    } finally {
      setBulkBusy(false);
    }
  };

  const modifyPicked = (patch: MailPatch) => {
    const ids = pickedIds;
    void runBulk(
      () => api.google({ action: "modify_mail", ids, ...patch }),
      () => {
        const changed = new Set(ids);
        ids.forEach((id) => detailCache.current.delete(id));
        setMails((prev) =>
          prev?.flatMap((m) => {
            if (!changed.has(m.id)) return [m];
            const next = applyPatchToMail(m, patch);
            return leavesCurrentFilter(next) ? [] : [next];
          }),
        );
        const open = mails?.find((m) => m.id === selectedRef.current);
        if (!open || !changed.has(open.id)) return;
        if (leavesCurrentFilter(applyPatchToMail(open, patch))) closeDetail();
        else setDetail((prev) => prev && { ...prev, mail: applyPatchToMail(prev.mail, patch) });
      },
    );
  };

  const emptyTrash = () =>
    void runBulk(
      () => api.google({ action: "empty_mail_trash" }),
      () => {
        detailCache.current.clear();
        setMails([]);
        closeDetail();
      },
    );

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b border-line bg-panel px-4 py-2.5">
        <div className="flex flex-wrap gap-1.5">
          {MAIL_FILTERS.map((f) => (
            <button
              key={f.id}
              type="button"
              aria-pressed={preset === f.id}
              onClick={() => {
                setPreset(f.id);
                setSearchInput("");
                setCustomQuery("");
              }}
              className={`${BUTTON} ${preset === f.id ? "border-shell/70 text-shell" : ""}`}
            >
              {f.label}
            </button>
          ))}
        </div>
        <form
          className="flex min-w-48 flex-1 items-center gap-1.5 sm:max-w-xs"
          onSubmit={(e) => {
            e.preventDefault();
            const q = searchInput.trim();
            if (!q) {
              setPreset("unread");
              setCustomQuery("");
              return;
            }
            setCustomQuery(q);
            setPreset("custom");
          }}
        >
          <input
            type="search"
            value={searchInput}
            onChange={(e) => {
              setSearchInput(e.target.value);
              if (e.target.value === "" && preset === "custom") {
                setCustomQuery("");
                setPreset("unread");
              }
            }}
            placeholder="메일 검색 (예: from:kim, 제목)"
            aria-label="메일 검색"
            className="min-w-0 flex-1 rounded-md border border-line bg-ink px-2.5 py-1 text-xs placeholder:text-muted"
          />
          <button type="submit" disabled={!online} className={BUTTON}>
            검색
          </button>
        </form>
        <button
          type="button"
          disabled={!online || listLoading}
          onClick={reload}
          className={`${BUTTON} ml-auto`}
        >
          {listLoading ? "불러오는 중…" : "새로고침"}
        </button>
      </div>
      {!canModify && (
        <div className="flex items-center justify-between gap-2 border-b border-line bg-raised/60 px-4 py-1.5 text-xs text-muted">
          <span>별표·보관함·휴지통 기능을 사용하려면 계정 설정에서 Google을 다시 연결해 주세요.</span>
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
          disabled={!online || working || !canDelete || !mails?.length}
          hint={canDelete ? undefined : "휴지통을 비우려면 계정 설정에서 Google을 다시 연결해 주세요."}
          onEmpty={emptyTrash}
        />
      )}

      <SplitPane
        storageKey="kame-google-mail-split"
        onDraggingChange={setResizing}
        left={
          <div className="min-h-0 flex-1 overflow-y-auto">
            {listError ? (
              <div className="p-3">
                <LoadError what="메일을" error={listError} onRetry={reload} />
              </div>
            ) : !mails ? (
              <div className="p-6">
                <Empty>{online ? "불러오는 중…" : "서버에 연결되면 표시됩니다."}</Empty>
              </div>
            ) : mails.length === 0 ? (
              <div className="p-6">
                <Empty>메일이 없습니다.</Empty>
              </div>
            ) : (
              <>
              {canModify && (
                <SelectionBar
                  total={mails.length}
                  count={pickedIds.length}
                  onAll={(all) => setPicked(new Set(all ? mails.map((m) => m.id) : []))}
                  onClear={() => setPicked(new Set())}
                >
                  {(inTrash
                    ? [["복원", { trash: false }] as const]
                    : [
                        preset === "archive"
                          ? (["받은편지함", { archive: false }] as const)
                          : (["보관", { archive: true }] as const),
                        ["읽음", { unread: false }] as const,
                        ["안 읽음", { unread: true }] as const,
                        ["휴지통", { trash: true }] as const,
                      ]
                  ).map(([label, patch]) => (
                    <button
                      key={label}
                      type="button"
                      disabled={!online || working}
                      onClick={() => modifyPicked(patch)}
                      className={ICON_ACTION}
                    >
                      {label}
                    </button>
                  ))}
                </SelectionBar>
              )}
              <ul className="divide-y divide-line">
                {mails.map((mail) => {
                  const sender = formatSender(mail.from);
                  const selected = selectedId === mail.id;
                  const starred = Boolean(mail.starred);
                  return (
                    <li
                      key={mail.id}
                      className={`group flex items-start gap-1 px-2 py-2.5 transition-colors ${
                        selected ? "bg-shell-deep/35" : "hover:bg-raised"
                      }`}
                    >
                      {canModify && (
                        <input
                          type="checkbox"
                          checked={picked.has(mail.id)}
                          onChange={() => setPicked((prev) => toggled(prev, mail.id))}
                          aria-label={`${mail.subject} 선택`}
                          className="mx-1.5 mt-1.5 shrink-0"
                        />
                      )}
                      <button
                        type="button"
                        disabled={!online || working}
                        aria-label={starred ? "별표 해제" : "별표 추가"}
                        title={starred ? "별표 해제" : "별표 추가"}
                        onClick={() => void modifyMail(mail, { starred: !starred })}
                        className={`mt-0.5 rounded p-1 transition-colors disabled:opacity-40 ${
                          starred ? "text-amber-400 hover:text-amber-300" : "text-muted/50 hover:text-text"
                        }`}
                      >
                        <StarIcon size={13} filled={starred} />
                      </button>
                      <button
                        type="button"
                        onClick={() => openMail(mail)}
                        className="min-w-0 flex-1 pr-1.5 text-left"
                      >
                        <div className="flex items-center gap-1.5">
                          <span
                            aria-label={mail.unread ? "안 읽음" : undefined}
                            className={`size-1.5 shrink-0 rounded-full ${
                              mail.unread ? "bg-shell" : "bg-transparent"
                            }`}
                          />
                          <span className={`min-w-0 flex-1 truncate text-xs ${mail.unread ? "font-semibold text-text" : "text-muted"}`}>
                            {sender.name}
                          </span>
                          <span className="shrink-0 text-[11px] text-muted tabular-nums">
                            {formatMailDate(mail.date)}
                          </span>
                        </div>
                        <p className={`mt-0.5 truncate pl-3 text-xs ${mail.unread ? "font-semibold text-text" : "text-text/90"}`}>
                          {mail.subject}
                        </p>
                        <p className="mt-0.5 line-clamp-1 pl-3 text-[11px] text-muted">
                          {mail.snippet}
                        </p>
                      </button>
                    </li>
                  );
                })}
              </ul>
              </>
            )}
          </div>
        }
        right={
          <div className="min-h-0 flex-1 overflow-y-auto bg-panel/40 p-5">
            {detailLoading ? (
              <Empty>메일 본문을 불러오는 중…</Empty>
            ) : detailError ? (
              <LoadError
                what="메일 본문을"
                error={detailError}
                onRetry={() => {
                  const target = mails?.find((m) => m.id === selectedId);
                  if (target) openMail(target);
                }}
              />
            ) : !detail ? (
              <Empty>목록에서 메일을 선택하면 본문이 표시됩니다.</Empty>
            ) : (
              <MailDetail
                key={detail.mail.id}
                mail={detail.mail}
                fallbackText={detail.fallbackText}
                resizing={resizing}
                online={online}
                busy={bulkBusy || busyId === detail.mail.id}
                inTrash={Boolean(detail.mail.trashed) || preset === "trash"}
                inArchive={preset === "archive" || detail.mail.in_inbox === false}
                onModify={(patch) => void modifyMail(detail.mail, patch)}
              />
            )}
          </div>
        }
      />
    </div>
  );
}

const PILL = "rounded-md border border-line bg-ink px-2 py-0.5 text-[11px] text-muted";
const ICON_ACTION =
  "inline-flex items-center gap-1 rounded-md border border-line bg-panel px-2 py-1 text-xs text-muted hover:bg-raised hover:text-text disabled:opacity-40";

interface MailDetailProps {
  mail: GoogleMail;
  fallbackText: string;
  resizing: boolean;
  online: boolean;
  busy: boolean;
  inTrash: boolean;
  inArchive: boolean;
  onModify: (patch: MailPatch) => void;
}

function MailDetail({
  mail,
  fallbackText,
  resizing,
  online,
  busy,
  inTrash,
  inArchive,
  onModify,
}: MailDetailProps) {
  const [mode, setMode] = useState<"html" | "text">("html");
  const starred = Boolean(mail.starred);
  const html = mode === "html" ? mail.html_body : null;
  // The sender may have given no name.
  const items = (mail.attachment_items ?? []).map((a) => ({ ...a, filename: a.filename || "이름 없는 첨부파일" }));
  // Those within the text of the mail are shown there, if it is.
  const images = items.filter((a) => isPreviewableImageMime(a.mime_type) && (!a.inline || !html));
  const others = items.filter((a) => !isPreviewableImageMime(a.mime_type));

  return (
    <article className="mx-auto max-w-4xl space-y-4">
      <header className="space-y-2 border-b border-line pb-4">
        <div className="flex flex-wrap items-start gap-2">
          <h2 className="selectable min-w-0 flex-1 text-base font-semibold break-words">{mail.subject}</h2>
          <div className="flex shrink-0 flex-wrap items-center gap-1.5">
            <button
              type="button"
              disabled={!online || busy}
              title={starred ? "별표 해제" : "별표 추가"}
              aria-label={starred ? "별표 해제" : "별표 추가"}
              onClick={() => onModify({ starred: !starred })}
              className={`${ICON_ACTION} ${starred ? "border-amber-400/50 text-amber-400" : ""}`}
            >
              <StarIcon size={13} filled={starred} />
            </button>
            <button
              type="button"
              disabled={!online || busy}
              onClick={() => onModify({ unread: !mail.unread })}
              className={ICON_ACTION}
            >
              {mail.unread ? "읽음" : "안 읽음"}
            </button>
            {inTrash ? (
              <button
                type="button"
                disabled={!online || busy}
                onClick={() => onModify({ trash: false })}
                className={ICON_ACTION}
              >
                <RestoreIcon size={13} />
                복원
              </button>
            ) : (
              <>
                <button
                  type="button"
                  disabled={!online || busy}
                  title={inArchive ? "받은편지함으로 이동" : "보관"}
                  onClick={() => onModify({ archive: !inArchive })}
                  className={ICON_ACTION}
                >
                  {inArchive ? <InboxIcon size={13} /> : <ArchiveIcon size={13} />}
                  {inArchive ? "받은편지함" : "보관"}
                </button>
                <button
                  type="button"
                  disabled={!online || busy}
                  title="휴지통으로 이동"
                  onClick={() => onModify({ trash: true })}
                  className={ICON_ACTION}
                >
                  <TrashIcon size={13} />
                  휴지통
                </button>
              </>
            )}
            {mail.html_body && (
              <div
                role="group"
                aria-label="본문 형식"
                className="flex shrink-0 gap-0.5 rounded-lg border border-line bg-panel p-0.5 text-xs"
              >
                {(["html", "text"] as const).map((id) => (
                  <button
                    key={id}
                    type="button"
                    aria-pressed={mode === id}
                    onClick={() => setMode(id)}
                    className={`rounded-md px-2.5 py-0.5 ${
                      mode === id ? "bg-shell-deep/60 font-medium text-text" : "text-muted hover:text-text"
                    }`}
                  >
                    {id === "html" ? "HTML" : "텍스트"}
                  </button>
                ))}
              </div>
            )}
          </div>
        </div>
        <dl className="space-y-1 text-xs text-muted">
          <div className="flex gap-2">
            <dt className="w-14 shrink-0">보낸 사람</dt>
            <dd className="selectable min-w-0 break-all text-text">{mail.from}</dd>
          </div>
          {mail.to && (
            <div className="flex gap-2">
              <dt className="w-14 shrink-0">받는 사람</dt>
              <dd className="selectable min-w-0 break-all text-text">{mail.to}</dd>
            </div>
          )}
          <div className="flex gap-2">
            <dt className="w-14 shrink-0">날짜</dt>
            <dd className="selectable">{mail.date}</dd>
          </div>
        </dl>
        {items.length === 0 && mail.attachments && mail.attachments.length > 0 && (
          <div className="flex flex-wrap gap-1.5 pt-1">
            {mail.attachments.map((name, i) => (
              <span key={`${name}-${i}`} className={PILL}>
                첨부: {name}
              </span>
            ))}
          </div>
        )}
        {others.length > 0 && (
          <div className="flex flex-wrap gap-1.5 pt-1">
            {others.map((item) => (
              <BlobDownload
                key={item.id}
                name={item.filename}
                label={[item.filename, formatFileSize(item.size)].filter(Boolean).join(" · ")}
                load={() => api.googleMailAttachmentBlob(mail.id, item.id, item.mime_type)}
                className={`${PILL} hover:bg-raised hover:text-text`}
              />
            ))}
          </div>
        )}
      </header>
      {html ? (
        <MailHtml html={html} inert={resizing} />
      ) : (
        <div className="selectable text-xs leading-6 break-words whitespace-pre-wrap text-text">
          {splitLinks(mail.body ?? fallbackText).map((part, i) =>
            part.href ? (
              <a
                key={i}
                href={part.href}
                title={part.href}
                onClick={(e) => {
                  e.preventDefault();
                  openExternal(part.href!);
                }}
                className="inline-block max-w-[min(100%,36rem)] truncate align-bottom text-shell hover:underline"
              >
                {part.text}
              </a>
            ) : (
              part.text
            ),
          )}
        </div>
      )}
      {images.length > 0 && (
        <section aria-label="첨부 이미지" className="grid gap-3 border-t border-line pt-4 sm:grid-cols-2">
          {images.map((item) => (
            <MailImage key={item.id} mailId={mail.id} item={item} />
          ))}
        </section>
      )}
    </article>
  );
}

function MailImage({ mailId, item }: { mailId: string; item: GoogleMailAttachment }) {
  const [image, setImage] = useState<{ blob: Blob; url: string }>();
  const [error, setError] = useState("");
  const [open, setOpen] = useState(false);
  const [revision, setRevision] = useState(0);
  const { id, mime_type: mime, filename } = item;

  useEffect(() => {
    const abort = new AbortController();
    let url: string | undefined;
    setError("");
    api.googleMailAttachmentBlob(mailId, id, mime, abort.signal).then(
      (blob) => {
        if (abort.signal.aborted) return;
        url = URL.createObjectURL(blob);
        setImage({ blob, url });
      },
      (e: Error) => {
        if (!abort.signal.aborted) setError(e.message);
      },
    );
    return () => {
      abort.abort();
      if (url) URL.revokeObjectURL(url);
      setImage(undefined);
    };
  }, [mailId, id, mime, revision]);

  return (
    <figure className="min-w-0 overflow-hidden rounded-lg border border-line bg-panel">
      {error ? (
        <div className="p-3">
          <LoadError what="이미지를" error={error} onRetry={() => setRevision((n) => n + 1)} />
        </div>
      ) : image ? (
        <button
          type="button"
          aria-label={`${filename} 크게 보기`}
          onClick={() => setOpen(true)}
          className="block w-full cursor-zoom-in"
        >
          <img src={image.url} alt={filename} className="h-52 w-full object-contain" />
        </button>
      ) : (
        <div className="flex h-52 items-center justify-center text-xs text-muted">이미지를 불러오는 중…</div>
      )}
      <figcaption className="flex items-center gap-2 border-t border-line px-3 py-1.5 text-xs text-muted">
        <span title={filename} className="min-w-0 flex-1 truncate">
          {[filename, formatFileSize(item.size)].filter(Boolean).join(" · ")}
        </span>
        <BlobDownload
          name={filename}
          load={async () => image?.blob ?? (await api.googleMailAttachmentBlob(mailId, id, mime))}
        />
      </figcaption>
      {open && image && (
        <ImageLightboxModal
          src={image.url}
          label={filename}
          downloadUrl={image.url}
          downloadName={filename}
          onClose={() => setOpen(false)}
        />
      )}
    </figure>
  );
}
