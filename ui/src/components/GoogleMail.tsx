import { useEffect, useRef, useState } from "react";
import { api } from "../api";
import {
  formatFileSize,
  formatMailDate,
  formatSender,
  isPreviewableImageMime,
  splitLinks,
  stripAiWarning,
} from "../google";
import type { GoogleMail, GoogleMailAttachment } from "../types";
import { BlobDownload } from "./BlobDownload";
import { ImageLightboxModal } from "./ImageViewer";
import { MailHtml } from "./MailHtml";
import { openExternal } from "./Markdown";
import { BUTTON, Empty, LoadError } from "./SettingsParts";
import { SplitPane } from "./SplitPane";

const MAIL_FILTERS = [
  { id: "unread", label: "안 읽은 메일", query: undefined },
  { id: "inbox", label: "받은편지함", query: "in:inbox" },
  { id: "recent", label: "최근 7일", query: "newer_than:7d" },
] as const;

export function MailPane({ online }: { online: boolean }) {
  const [preset, setPreset] = useState<(typeof MAIL_FILTERS)[number]["id"] | "custom">("unread");
  const [searchInput, setSearchInput] = useState("");
  const [customQuery, setCustomQuery] = useState("");
  const [mails, setMails] = useState<GoogleMail[]>();
  const [listLoading, setListLoading] = useState(false);
  const [listError, setListError] = useState("");
  const [selectedId, setSelectedId] = useState<string>();
  const [detail, setDetail] = useState<{ mail: GoogleMail; fallbackText: string }>();
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState("");
  const [resizing, setResizing] = useState(false);
  const [revision, setRevision] = useState(0);
  const detailSeq = useRef(0);
  const reload = () => setRevision((n) => n + 1);

  const activeQuery =
    preset === "custom"
      ? customQuery
      : MAIL_FILTERS.find((f) => f.id === preset)?.query;

  useEffect(() => {
    if (!online) return;
    let current = true;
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
          setMails(reply.mails ?? []);
          setListError("");
        },
        (e: Error) => {
          if (current) setListError(e.message);
        },
      )
      .finally(() => {
        if (current) setListLoading(false);
      });
    return () => {
      current = false;
    };
  }, [online, activeQuery, revision]);

  const openMail = (mail: GoogleMail) => {
    setSelectedId(mail.id);
    setDetailError("");
    setDetailLoading(true);
    const seq = ++detailSeq.current;
    api
      .google({ action: "read_mail", id: mail.id })
      .then(
        (reply) => {
          if (detailSeq.current !== seq) return;
          const loaded = reply.mails?.[0] ?? mail;
          setDetail({ mail: loaded, fallbackText: stripAiWarning(reply.text) });
        },
        (e: Error) => {
          if (detailSeq.current === seq) setDetailError(e.message);
        },
      )
      .finally(() => {
        if (detailSeq.current === seq) setDetailLoading(false);
      });
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b border-line bg-panel px-4 py-2.5">
        <div className="flex gap-1.5">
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
          className="flex min-w-52 flex-1 items-center gap-1.5 sm:max-w-sm"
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
              <ul className="divide-y divide-line">
                {mails.map((mail) => {
                  const sender = formatSender(mail.from);
                  const selected = selectedId === mail.id;
                  return (
                    <li key={mail.id}>
                      <button
                        type="button"
                        onClick={() => openMail(mail)}
                        className={`w-full px-3.5 py-2.5 text-left transition-colors ${
                          selected ? "bg-shell-deep/35" : "hover:bg-raised"
                        }`}
                      >
                        <div className="flex items-center gap-2">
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
                        <p className={`mt-0.5 truncate pl-3.5 text-xs ${mail.unread ? "font-semibold text-text" : "text-text/90"}`}>
                          {mail.subject}
                        </p>
                        <p className="mt-0.5 line-clamp-1 pl-3.5 text-[11px] text-muted">
                          {mail.snippet}
                        </p>
                      </button>
                    </li>
                  );
                })}
              </ul>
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
              />
            )}
          </div>
        }
      />
    </div>
  );
}

const PILL = "rounded-md border border-line bg-ink px-2 py-0.5 text-[11px] text-muted";

function MailDetail({ mail, fallbackText, resizing }: { mail: GoogleMail; fallbackText: string; resizing: boolean }) {
  const [mode, setMode] = useState<"html" | "text">("html");
  const html = mode === "html" ? mail.html_body : null;
  // The sender may have given no name.
  const items = (mail.attachment_items ?? []).map((a) => ({ ...a, filename: a.filename || "이름 없는 첨부파일" }));
  // Those within the text of the mail are shown there, if it is.
  const images = items.filter((a) => isPreviewableImageMime(a.mime_type) && (!a.inline || !html));
  const others = items.filter((a) => !isPreviewableImageMime(a.mime_type));

  return (
    <article className="mx-auto max-w-4xl space-y-4">
      <header className="space-y-2 border-b border-line pb-4">
        <div className="flex items-start gap-3">
          <h2 className="selectable min-w-0 flex-1 text-base font-semibold break-words">{mail.subject}</h2>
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
