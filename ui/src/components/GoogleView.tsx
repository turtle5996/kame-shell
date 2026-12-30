import { useCallback, useEffect, useRef, useState, type FormEvent } from "react";
import { api } from "../api";
import {
  buildEventRequest,
  driveKindLabel,
  eventDay,
  eventFormDefaults,
  formatEventTime,
  formatMailDate,
  formatSender,
  localIsoDate,
  stripAiWarning,
  type EventFormValues,
} from "../google";
import type { GoogleAccount, GoogleEvent, GoogleFile, GoogleMail, GoogleReply } from "../types";
import { openExternal } from "./Markdown";
import { BUTTON, Empty, FIELD, Labeled, LoadError, OutcomeText, PRIMARY, useJob } from "./SettingsParts";

type Tab = "calendar" | "mail" | "drive";

const TABS: readonly { id: Tab; label: string }[] = [
  { id: "calendar", label: "캘린더" },
  { id: "mail", label: "메일" },
  { id: "drive", label: "드라이브" },
];

const DAYS = [
  [1, "오늘"],
  [7, "7일"],
  [30, "30일"],
] as const;

const MAIL_FILTERS = [
  { id: "unread", label: "안 읽은 메일", query: undefined },
  { id: "inbox", label: "받은편지함", query: "in:inbox" },
  { id: "recent", label: "최근 7일", query: "newer_than:7d" },
] as const;

const dayFormat = new Intl.DateTimeFormat("ko", {
  month: "long",
  day: "numeric",
  weekday: "short",
  timeZone: "UTC",
});

function formatEventDay(day: string): string {
  const ms = Date.parse(day);
  return Number.isNaN(ms) ? day : dayFormat.format(new Date(ms));
}

interface Props {
  online: boolean;
  onBack: () => void;
  onOpenGoogleSettings: () => void;
}

export function GoogleView({ online, onBack, onOpenGoogleSettings }: Props) {
  const [tab, setTab] = useState<Tab>("calendar");
  const [account, setAccount] = useState<GoogleAccount>();
  const [error, setError] = useState("");

  const loadAccount = useCallback(() => {
    if (!online) return;
    api.googleAccount().then(
      (found) => {
        setAccount(found);
        setError("");
      },
      (e: Error) => setError(e.message),
    );
  }, [online]);

  useEffect(() => {
    loadAccount();
  }, [loadAccount]);

  const missingConsent = account?.connected
    ? (tab === "calendar" && !account.calendar) ||
      (tab === "mail" && !account.mail) ||
      (tab === "drive" && !account.drive)
    : false;

  return (
    <section aria-label="캘린더 및 메일" className="absolute inset-0 flex flex-col bg-ink">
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
        <h1 className="text-sm font-semibold">캘린더 · 메일</h1>
        {account?.connected && account.email && (
          <span className="rounded-full border border-line bg-panel px-2.5 py-0.5 text-xs text-muted">
            {account.email}
          </span>
        )}
        <div role="tablist" aria-label="Google 서비스" className="flex items-center gap-1 rounded-lg border border-line bg-panel p-0.5">
          {TABS.map((item) => (
            <button
              key={item.id}
              type="button"
              role="tab"
              aria-selected={tab === item.id}
              onClick={() => setTab(item.id)}
              className={`rounded-md px-3 py-1 text-xs transition-colors ${
                tab === item.id ? "bg-shell-deep/60 font-medium text-text" : "text-muted hover:text-text"
              }`}
            >
              {item.label}
            </button>
          ))}
        </div>
        <div className="ml-auto flex items-center gap-2">
          <button type="button" onClick={onOpenGoogleSettings} className={BUTTON}>
            계정 설정
          </button>
        </div>
      </header>

      {error ? (
        <div className="p-4">
          <LoadError what="Google 계정 정보를" error={error} onRetry={loadAccount} />
        </div>
      ) : !account ? (
        <div className="p-6">
          <Empty>{online ? "불러오는 중…" : "서버에 연결되면 표시됩니다."}</Empty>
        </div>
      ) : !account.connected ? (
        <div className="flex flex-1 items-center justify-center p-6">
          <div className="max-w-md space-y-3 rounded-xl border border-line bg-panel p-6 text-center">
            <h2 className="text-base font-semibold">Google 계정이 연결되어 있지 않습니다</h2>
            <p className="text-xs leading-5 text-muted">
              설정 → Google 연동에서 계정을 연결하면 이곳에서 캘린더 일정과 메일, 드라이브 파일을 바로 확인하고
              일정을 관리할 수 있습니다.
            </p>
            <div className="pt-1">
              <button type="button" onClick={onOpenGoogleSettings} className={PRIMARY}>
                Google 계정 연결하기
              </button>
            </div>
          </div>
        </div>
      ) : missingConsent ? (
        <div className="flex flex-1 items-center justify-center p-6">
          <div className="max-w-md space-y-3 rounded-xl border border-line bg-panel p-6 text-center">
            <h2 className="text-base font-semibold">
              {TABS.find((t) => t.id === tab)?.label} 접근 권한이 허용되지 않았습니다
            </h2>
            <p className="text-xs leading-5 text-muted">
              Google 연동 설정에서 계정을 다시 연결하면서 필요한 권한을 모두 선택해 주세요.
            </p>
            <div className="pt-1">
              <button type="button" onClick={onOpenGoogleSettings} className={PRIMARY}>
                권한 다시 연결하기
              </button>
            </div>
          </div>
        </div>
      ) : tab === "calendar" ? (
        <CalendarPane online={online} />
      ) : tab === "mail" ? (
        <MailPane online={online} />
      ) : (
        <DrivePane online={online} />
      )}
    </section>
  );
}

function CalendarPane({ online }: { online: boolean }) {
  const [days, setDays] = useState(7);
  const [queryInput, setQueryInput] = useState("");
  const [query, setQuery] = useState("");
  const [found, setFound] = useState<GoogleReply>();
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [editor, setEditor] = useState<{ mode: "create" } | { mode: "edit"; event: GoogleEvent }>();
  const [form, setForm] = useState<EventFormValues>(() => eventFormDefaults());
  const [formError, setFormError] = useState("");
  const [doomed, setDoomed] = useState<string>();
  const [revision, setRevision] = useState(0);
  const { working, outcome, run, clear } = useJob<"save" | "delete">();
  const reload = () => setRevision((n) => n + 1);

  useEffect(() => {
    if (!online) return;
    let current = true;
    setLoading(true);
    const last = new Date();
    last.setDate(last.getDate() + days - 1);
    api
      .google({
        action: "events",
        to: localIsoDate(last),
        ...(query && { query }),
      })
      .then(
        (reply) => {
          if (!current) return;
          setFound(reply);
          setError("");
        },
        (e: Error) => {
          if (current) setError(e.message);
        },
      )
      .finally(() => {
        if (current) setLoading(false);
      });
    return () => {
      current = false;
    };
  }, [online, days, query, revision]);

  const openCreate = () => {
    clear();
    setFormError("");
    setForm(eventFormDefaults());
    setEditor({ mode: "create" });
  };

  const openEdit = (event: GoogleEvent) => {
    clear();
    setFormError("");
    setForm(eventFormDefaults(event));
    setEditor({ mode: "edit", event });
  };

  const submitForm = (e: FormEvent) => {
    e.preventDefault();
    if (!editor) return;
    const built = buildEventRequest(form, editor.mode === "edit" ? editor.event : undefined);
    if ("error" in built) {
      setFormError(built.error);
      return;
    }
    setFormError("");
    void run("save", async () => {
      await api.google(built.request);
      const message = editor.mode === "edit" ? "일정을 수정했습니다." : "일정을 추가했습니다.";
      setEditor(undefined);
      reload();
      return { ok: true, message };
    });
  };

  const remove = (event: GoogleEvent) =>
    void run("delete", async () => {
      await api.google({ action: "delete_event", id: event.id, calendar: event.calendar });
      setDoomed(undefined);
      reload();
      return { ok: true, message: "일정을 삭제했습니다." };
    });

  const events = found?.events ?? [];

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b border-line bg-panel px-4 py-2.5">
        <div className="flex gap-1.5">
          {DAYS.map(([n, label]) => (
            <button
              key={n}
              type="button"
              aria-pressed={days === n}
              onClick={() => setDays(n)}
              className={`${BUTTON} ${days === n ? "border-shell/70 text-shell" : ""}`}
            >
              {label}
            </button>
          ))}
        </div>
        <form
          className="flex min-w-48 flex-1 items-center gap-1.5 sm:max-w-xs"
          onSubmit={(e) => {
            e.preventDefault();
            setQuery(queryInput.trim());
          }}
        >
          <input
            type="search"
            value={queryInput}
            onChange={(e) => {
              setQueryInput(e.target.value);
              if (e.target.value === "") setQuery("");
            }}
            placeholder="일정 검색"
            aria-label="일정 검색"
            className="min-w-0 flex-1 rounded-md border border-line bg-ink px-2.5 py-1 text-xs placeholder:text-muted"
          />
          <button type="submit" disabled={!online} className={BUTTON}>
            검색
          </button>
        </form>
        <div className="ml-auto flex items-center gap-2">
          <button type="button" disabled={!online || loading} onClick={reload} className={BUTTON}>
            {loading ? "불러오는 중…" : "새로고침"}
          </button>
          <button type="button" disabled={!online} onClick={openCreate} className={PRIMARY}>
            + 일정 추가
          </button>
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto p-4">
        <div className="mx-auto max-w-4xl space-y-4">
          {outcome && <OutcomeText outcome={outcome} />}

          {editor && (
            <form
              onSubmit={submitForm}
              className="space-y-3 rounded-xl border border-shell/40 bg-panel p-4"
            >
              <div className="flex items-center justify-between">
                <h2 className="text-sm font-semibold">
                  {editor.mode === "edit" ? "일정 수정" : "새 일정 추가"}
                </h2>
                <button
                  type="button"
                  onClick={() => setEditor(undefined)}
                  className="text-xs text-muted hover:text-text"
                >
                  닫기
                </button>
              </div>
              <div className="grid gap-3 sm:grid-cols-2">
                <Labeled label="제목">
                  {(id) => (
                    <input
                      id={id}
                      required
                      value={form.title}
                      onChange={(e) => setForm({ ...form, title: e.target.value })}
                      className={FIELD}
                    />
                  )}
                </Labeled>
                <Labeled label="장소 (선택)">
                  {(id) => (
                    <input
                      id={id}
                      value={form.location}
                      onChange={(e) => setForm({ ...form, location: e.target.value })}
                      className={FIELD}
                    />
                  )}
                </Labeled>
              </div>
              <label className="inline-flex items-center gap-2 text-xs text-muted">
                <input
                  type="checkbox"
                  checked={form.allDay}
                  onChange={(e) => setForm({ ...form, allDay: e.target.checked })}
                />
                종일 일정
              </label>
              <div className="grid gap-3 sm:grid-cols-4">
                <Labeled label="시작 날짜">
                  {(id) => (
                    <input
                      id={id}
                      type="date"
                      required
                      value={form.startDate}
                      onChange={(e) =>
                        setForm((prev) => ({
                          ...prev,
                          startDate: e.target.value,
                          endDate: prev.endDate === prev.startDate ? e.target.value : prev.endDate,
                        }))
                      }
                      className={FIELD}
                    />
                  )}
                </Labeled>
                {!form.allDay && (
                  <Labeled label="시작 시각">
                    {(id) => (
                      <input
                        id={id}
                        type="time"
                        required
                        value={form.startTime}
                        onChange={(e) => setForm({ ...form, startTime: e.target.value })}
                        className={FIELD}
                      />
                    )}
                  </Labeled>
                )}
                <Labeled label="끝 날짜">
                  {(id) => (
                    <input
                      id={id}
                      type="date"
                      value={form.endDate}
                      onChange={(e) => setForm({ ...form, endDate: e.target.value })}
                      className={FIELD}
                    />
                  )}
                </Labeled>
                {!form.allDay && (
                  <Labeled label="끝 시각 (비우면 1시간)">
                    {(id) => (
                      <input
                        id={id}
                        type="time"
                        value={form.endTime}
                        onChange={(e) => setForm({ ...form, endTime: e.target.value })}
                        className={FIELD}
                      />
                    )}
                  </Labeled>
                )}
              </div>
              <Labeled label="설명 (선택)">
                {(id) => (
                  <textarea
                    id={id}
                    rows={2}
                    value={form.description}
                    onChange={(e) => setForm({ ...form, description: e.target.value })}
                    className={FIELD}
                  />
                )}
              </Labeled>
              {formError && <p className="text-xs text-danger">{formError}</p>}
              <div className="flex justify-end gap-2">
                <button type="button" onClick={() => setEditor(undefined)} className={BUTTON}>
                  취소
                </button>
                <button type="submit" disabled={!online || working !== undefined} className={PRIMARY}>
                  {working === "save" ? "저장 중…" : editor.mode === "edit" ? "수정 저장" : "추가"}
                </button>
              </div>
            </form>
          )}

          {error ? (
            <LoadError what="일정을" error={error} onRetry={reload} />
          ) : !found ? (
            <Empty>{online ? "불러오는 중…" : "서버에 연결되면 표시됩니다."}</Empty>
          ) : events.length === 0 ? (
            <Empty>{query ? "검색된 일정이 없습니다." : "이 기간에 일정이 없습니다."}</Empty>
          ) : (
            <div className="divide-y divide-line rounded-xl border border-line bg-panel">
              {events.map((event, i) => {
                const key = `${event.calendar}/${event.id}`;
                const showDay = i === 0 || eventDay(events[i - 1]!) !== eventDay(event);
                return (
                  <div key={key} className="flex items-start gap-4 px-4 py-3">
                    <span className="w-28 shrink-0 pt-0.5 text-xs font-medium text-muted">
                      {showDay && formatEventDay(eventDay(event))}
                    </span>
                    <span className="w-28 shrink-0 pt-0.5 text-xs text-muted tabular-nums">
                      {formatEventTime(event)}
                    </span>
                    <div className="min-w-0 flex-1 space-y-0.5">
                      <div className="flex items-center gap-2">
                        <button
                          type="button"
                          disabled={!event.link}
                          onClick={() => event.link && openExternal(event.link)}
                          className="truncate text-left font-medium enabled:hover:underline"
                        >
                          {event.title}
                        </button>
                      </div>
                      <p className="truncate text-xs text-muted">
                        {[event.location, event.calendar_name].filter(Boolean).join(" · ")}
                      </p>
                      {event.description && (
                        <p className="line-clamp-2 whitespace-pre-wrap text-xs text-muted/90">
                          {event.description}
                        </p>
                      )}
                    </div>
                    {event.writable && (
                      <div className="flex shrink-0 items-center gap-2 pt-0.5 text-xs">
                        <button
                          type="button"
                          disabled={!online || working !== undefined}
                          onClick={() => openEdit(event)}
                          className="text-muted hover:text-text disabled:opacity-40"
                        >
                          수정
                        </button>
                        <button
                          type="button"
                          disabled={!online || working !== undefined}
                          onClick={() => (doomed === key ? remove(event) : setDoomed(key))}
                          onBlur={() => setDoomed(undefined)}
                          className={`disabled:opacity-40 ${
                            doomed === key ? "text-danger" : "text-muted hover:text-danger"
                          }`}
                        >
                          {doomed === key ? "정말 삭제" : "삭제"}
                        </button>
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

function MailPane({ online }: { online: boolean }) {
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

      <div className="grid min-h-0 flex-1 grid-cols-1 md:grid-cols-[minmax(280px,380px)_1fr]">
        <div className="min-h-0 overflow-y-auto border-b border-line md:border-r md:border-b-0">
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

        <div className="min-h-0 overflow-y-auto bg-panel/40 p-5">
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
            <article className="mx-auto max-w-3xl space-y-4">
              <header className="space-y-2 border-b border-line pb-4">
                <h2 className="selectable text-base font-semibold">{detail.mail.subject}</h2>
                <dl className="space-y-1 text-xs text-muted">
                  <div className="flex gap-2">
                    <dt className="w-14 shrink-0">보낸 사람</dt>
                    <dd className="selectable min-w-0 break-all text-text">{detail.mail.from}</dd>
                  </div>
                  {detail.mail.to && (
                    <div className="flex gap-2">
                      <dt className="w-14 shrink-0">받는 사람</dt>
                      <dd className="selectable min-w-0 break-all text-text">{detail.mail.to}</dd>
                    </div>
                  )}
                  <div className="flex gap-2">
                    <dt className="w-14 shrink-0">날짜</dt>
                    <dd className="selectable">{detail.mail.date}</dd>
                  </div>
                </dl>
                {detail.mail.attachments && detail.mail.attachments.length > 0 && (
                  <div className="flex flex-wrap gap-1.5 pt-1">
                    {detail.mail.attachments.map((name, idx) => (
                      <span
                        key={`${name}-${idx}`}
                        className="rounded-md border border-line bg-ink px-2 py-0.5 text-[11px] text-muted"
                      >
                        첨부: {name}
                      </span>
                    ))}
                  </div>
                )}
              </header>
              <div className="selectable whitespace-pre-wrap break-words text-xs leading-6 text-text">
                {detail.mail.body ?? detail.fallbackText}
              </div>
            </article>
          )}
        </div>
      </div>
    </div>
  );
}

function DrivePane({ online }: { online: boolean }) {
  const [searchInput, setSearchInput] = useState("");
  const [query, setQuery] = useState("");
  const [files, setFiles] = useState<GoogleFile[]>();
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [selectedId, setSelectedId] = useState<string>();
  const [preview, setPreview] = useState<{ file: GoogleFile; text: string }>();
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState("");
  const [revision, setRevision] = useState(0);
  const previewSeq = useRef(0);
  const reload = () => setRevision((n) => n + 1);

  useEffect(() => {
    if (!online) return;
    let current = true;
    setLoading(true);
    api
      .google({
        action: "drive",
        limit: 25,
        ...(query && { query }),
      })
      .then(
        (reply) => {
          if (!current) return;
          setFiles(reply.files ?? []);
          setError("");
        },
        (e: Error) => {
          if (current) setError(e.message);
        },
      )
      .finally(() => {
        if (current) setLoading(false);
      });
    return () => {
      current = false;
    };
  }, [online, query, revision]);

  const openFile = (file: GoogleFile) => {
    setSelectedId(file.id);
    setPreviewError("");
    setPreviewLoading(true);
    const seq = ++previewSeq.current;
    api
      .google({ action: "read_file", id: file.id })
      .then(
        (reply) => {
          if (previewSeq.current !== seq) return;
          const loaded = reply.files?.[0] ?? file;
          setPreview({
            file: loaded,
            text: loaded.content ?? stripAiWarning(reply.text),
          });
        },
        (e: Error) => {
          if (previewSeq.current === seq) setPreviewError(e.message);
        },
      )
      .finally(() => {
        if (previewSeq.current === seq) setPreviewLoading(false);
      });
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b border-line bg-panel px-4 py-2.5">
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
            placeholder="드라이브 파일 검색"
            aria-label="드라이브 파일 검색"
            className="min-w-0 flex-1 rounded-md border border-line bg-ink px-2.5 py-1 text-xs placeholder:text-muted"
          />
          <button type="submit" disabled={!online} className={BUTTON}>
            검색
          </button>
        </form>
        <button
          type="button"
          disabled={!online || loading}
          onClick={reload}
          className={`${BUTTON} ml-auto`}
        >
          {loading ? "불러오는 중…" : "새로고침"}
        </button>
      </div>

      <div className="grid min-h-0 flex-1 grid-cols-1 md:grid-cols-[minmax(280px,380px)_1fr]">
        <div className="min-h-0 overflow-y-auto border-b border-line md:border-r md:border-b-0">
          {error ? (
            <div className="p-3">
              <LoadError what="파일 목록을" error={error} onRetry={reload} />
            </div>
          ) : !files ? (
            <div className="p-6">
              <Empty>{online ? "불러오는 중…" : "서버에 연결되면 표시됩니다."}</Empty>
            </div>
          ) : files.length === 0 ? (
            <div className="p-6">
              <Empty>파일이 없습니다.</Empty>
            </div>
          ) : (
            <ul className="divide-y divide-line">
              {files.map((file) => (
                <li key={file.id}>
                  <button
                    type="button"
                    onClick={() => openFile(file)}
                    className={`w-full px-3.5 py-2.5 text-left transition-colors ${
                      selectedId === file.id ? "bg-shell-deep/35" : "hover:bg-raised"
                    }`}
                  >
                    <p className="truncate text-xs font-medium text-text">{file.name}</p>
                    <p className="mt-0.5 flex items-center justify-between text-[11px] text-muted">
                      <span className="truncate">{driveKindLabel(file.mime_type)}</span>
                      <span className="shrink-0 tabular-nums">{file.modified_at.slice(0, 10)}</span>
                    </p>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>

        <div className="min-h-0 overflow-y-auto bg-panel/40 p-5">
          {previewLoading ? (
            <Empty>파일 내용을 불러오는 중…</Empty>
          ) : previewError ? (
            <LoadError
              what="파일 내용을"
              error={previewError}
              onRetry={() => {
                const target = files?.find((f) => f.id === selectedId);
                if (target) openFile(target);
              }}
            />
          ) : !preview ? (
            <Empty>목록에서 파일을 선택하면 텍스트 미리보기가 표시됩니다.</Empty>
          ) : (
            <article className="mx-auto max-w-3xl space-y-4">
              <header className="flex flex-wrap items-center justify-between gap-2 border-b border-line pb-3">
                <div className="min-w-0">
                  <h2 className="selectable truncate text-base font-semibold">{preview.file.name}</h2>
                  <p className="text-xs text-muted">
                    {driveKindLabel(preview.file.mime_type)} · 수정 {preview.file.modified_at.slice(0, 10)}
                  </p>
                </div>
                {preview.file.link && (
                  <button
                    type="button"
                    onClick={() => preview.file.link && openExternal(preview.file.link)}
                    className={BUTTON}
                  >
                    브라우저에서 열기
                  </button>
                )}
              </header>
              <div className="selectable whitespace-pre-wrap break-words text-xs leading-6 text-text">
                {preview.text}
              </div>
            </article>
          )}
        </div>
      </div>
    </div>
  );
}
