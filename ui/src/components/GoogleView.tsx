import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import { api } from "../api";
import {
  buildEventRequest,
  buildMonthGrid,
  eventDay,
  eventFormDefaults,
  eventsForDay,
  formatEventTime,
  localIsoDate,
  type EventFormValues,
  type MonthDay,
} from "../google";
import type { GoogleAccount, GoogleEvent, GoogleReply } from "../types";
import { DrivePane } from "./GoogleDrive";
import { MailPane } from "./GoogleMail";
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

const VIEW_KEY = "kame-google-calendar-view";
type CalendarView = "calendar" | "list";

const VIEWS: readonly { id: CalendarView; label: string }[] = [
  { id: "calendar", label: "달력" },
  { id: "list", label: "목록" },
];

const loadView = (): CalendarView => {
  try {
    return localStorage.getItem(VIEW_KEY) === "list" ? "list" : "calendar";
  } catch {
    return "calendar";
  }
};

const WEEKDAYS = ["일", "월", "화", "수", "목", "금", "토"];
const PILLS_PER_DAY = 3;

const eventKey = (event: GoogleEvent) => `${event.calendar}/${event.id}`;

interface Props {
  online: boolean;
  onBack: () => void;
  onOpenGoogleSettings: () => void;
}

export function GoogleView({ online, onBack, onOpenGoogleSettings }: Props) {
  const [tab, setTab] = useState<Tab>("calendar");
  const [visited, setVisited] = useState<Set<Tab>>(() => new Set(["calendar"]));
  const [account, setAccount] = useState<GoogleAccount>();
  const [error, setError] = useState("");

  const selectTab = (next: Tab) => {
    setTab(next);
    setVisited((prev) => (prev.has(next) ? prev : new Set(prev).add(next)));
  };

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
              onClick={() => selectTab(item.id)}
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
      ) : (
        <>
          {missingConsent && (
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
          )}
          {account.calendar && visited.has("calendar") && (
            <div className={tab === "calendar" && !missingConsent ? "flex min-h-0 flex-1 flex-col" : "hidden"}>
              <CalendarPane online={online} />
            </div>
          )}
          {account.mail && visited.has("mail") && (
            <div className={tab === "mail" && !missingConsent ? "flex min-h-0 flex-1 flex-col" : "hidden"}>
              <MailPane
                online={online}
                canModify={account.mail_modify ?? false}
                canDelete={account.mail_delete ?? false}
                onOpenSettings={onOpenGoogleSettings}
              />
            </div>
          )}
          {account.drive && visited.has("drive") && (
            <div className={tab === "drive" && !missingConsent ? "flex min-h-0 flex-1 flex-col" : "hidden"}>
              <DrivePane
                online={online}
                canModify={account.drive_modify ?? false}
                onOpenSettings={onOpenGoogleSettings}
              />
            </div>
          )}
        </>
      )}
    </section>
  );
}

function CalendarPane({ online }: { online: boolean }) {
  const [view, setView] = useState(loadView);
  const [selectedDay, setSelectedDay] = useState(() => localIsoDate());
  const [month, setMonth] = useState(() => {
    const now = new Date();
    return { year: now.getFullYear(), index: now.getMonth() };
  });
  const today = localIsoDate();
  const grid = useMemo(() => buildMonthGrid(month.year, month.index, today), [month, today]);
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
  const editorForm = useRef<HTMLFormElement>(null);

  // The list starts today, which is what a request without `from` does.
  const from = view === "calendar" ? grid[0]!.isoDate : undefined;
  const lastDay = new Date();
  lastDay.setDate(lastDay.getDate() + days - 1);
  const to = view === "calendar" ? grid.at(-1)!.isoDate : localIsoDate(lastDay);

  // It is above the calendar, which may be scrolled.
  useEffect(() => {
    if (editor) editorForm.current?.scrollIntoView({ block: "nearest" });
  }, [editor]);

  useEffect(() => {
    if (!online) return;
    let current = true;
    setLoading(true);
    api
      .google({
        action: "events",
        ...(from && { from }),
        to,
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
  }, [online, from, to, query, revision]);

  const chooseView = (next: CalendarView) => {
    if (next === view) return;
    setFound(undefined);
    setView(next);
    try {
      localStorage.setItem(VIEW_KEY, next);
    } catch {
      // Without storage it lasts until the view closes.
    }
  };

  const showMonth = (year: number, monthIndex: number) => {
    const first = new Date(year, monthIndex, 1);
    const firstDay = localIsoDate(first);
    setMonth({ year: first.getFullYear(), index: first.getMonth() });
    setSelectedDay(today.slice(0, 7) === firstDay.slice(0, 7) ? today : firstDay);
  };

  const openCreate = (day?: string) => {
    clear();
    setFormError("");
    setForm(eventFormDefaults(undefined, day));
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

  const eventActions = (event: GoogleEvent) => {
    if (!event.writable) return null;
    const key = eventKey(event);
    return (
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
    );
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b border-line bg-panel px-4 py-2.5">
        <div role="group" aria-label="보기" className="flex gap-0.5 rounded-lg border border-line bg-ink p-0.5 text-xs">
          {VIEWS.map((item) => (
            <button
              key={item.id}
              type="button"
              aria-pressed={view === item.id}
              onClick={() => chooseView(item.id)}
              className={`rounded-md px-2.5 py-0.5 ${
                view === item.id ? "bg-shell-deep/60 font-medium text-text" : "text-muted hover:text-text"
              }`}
            >
              {item.label}
            </button>
          ))}
        </div>
        {view === "calendar" ? (
          <div className="flex items-center gap-1.5">
            <button type="button" onClick={() => showMonth(month.year, month.index - 1)} className={BUTTON}>
              &lt; 이전
            </button>
            <h2 aria-live="polite" className="min-w-24 text-center text-sm font-semibold tabular-nums">
              {month.year}년 {month.index + 1}월
            </h2>
            <button type="button" onClick={() => showMonth(month.year, month.index + 1)} className={BUTTON}>
              다음 &gt;
            </button>
            <button
              type="button"
              onClick={() => {
                const now = new Date();
                showMonth(now.getFullYear(), now.getMonth());
              }}
              className={BUTTON}
            >
              오늘
            </button>
          </div>
        ) : (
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
        )}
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
          <button type="button" disabled={!online} onClick={() => openCreate(view === "calendar" ? selectedDay : undefined)} className={PRIMARY}>
            + 일정 추가
          </button>
        </div>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto p-4">
        <div className={`mx-auto space-y-4 ${view === "calendar" ? "max-w-7xl" : "max-w-4xl"}`}>
          {outcome && <OutcomeText outcome={outcome} />}

          {editor && (
            <form
              ref={editorForm}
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
          ) : view === "calendar" ? (
            <div className="grid items-start gap-4 lg:grid-cols-[minmax(0,1fr)_18rem]">
              <MonthGrid
                grid={grid}
                events={events}
                selectedDay={selectedDay}
                onSelect={setSelectedDay}
                onCreate={(day) => online && openCreate(day)}
              />
              <DayPanel
                day={selectedDay}
                events={eventsForDay(events, selectedDay)}
                online={online}
                onCreate={() => openCreate(selectedDay)}
                actions={eventActions}
              />
            </div>
          ) : events.length === 0 ? (
            <Empty>{query ? "검색된 일정이 없습니다." : "이 기간에 일정이 없습니다."}</Empty>
          ) : (
            <div className="divide-y divide-line rounded-xl border border-line bg-panel">
              {events.map((event, i) => {
                const showDay = i === 0 || eventDay(events[i - 1]!) !== eventDay(event);
                return (
                  <div key={eventKey(event)} className="flex items-start gap-4 px-4 py-3">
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
                    {eventActions(event)}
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

interface MonthGridProps {
  grid: MonthDay[];
  events: GoogleEvent[];
  selectedDay: string;
  onSelect: (day: string) => void;
  onCreate: (day: string) => void;
}

function MonthGrid({ grid, events, selectedDay, onSelect, onCreate }: MonthGridProps) {
  return (
    <div className="overflow-hidden rounded-xl border border-line bg-panel">
      <div className="grid grid-cols-7 border-b border-line text-center text-xs text-muted">
        {WEEKDAYS.map((label, i) => (
          <span key={label} className={`py-1.5 ${i === 0 ? "text-danger" : ""}`}>
            {label}
          </span>
        ))}
      </div>
      <div className="grid grid-cols-7 gap-px bg-line">
        {grid.map((cell) => {
          const found = eventsForDay(events, cell.isoDate);
          const selected = cell.isoDate === selectedDay;
          return (
            <button
              key={cell.isoDate}
              type="button"
              aria-pressed={selected}
              aria-current={cell.isToday ? "date" : undefined}
              aria-label={`${formatEventDay(cell.isoDate)}, 일정 ${found.length}개`}
              title="더블클릭하면 일정 추가"
              onClick={() => onSelect(cell.isoDate)}
              onDoubleClick={() => onCreate(cell.isoDate)}
              className={`flex min-h-24 min-w-0 flex-col gap-0.5 p-1 text-left select-none ${
                selected ? "bg-raised ring-1 ring-shell ring-inset" : "bg-panel hover:bg-raised"
              }`}
            >
              <span
                className={`flex size-5 items-center justify-center rounded-full text-[11px] tabular-nums ${
                  cell.isToday
                    ? "bg-shell-deep font-semibold text-text"
                    : `${cell.weekday === 0 ? "text-danger" : "text-text"} ${cell.inMonth ? "" : "opacity-40"}`
                }`}
              >
                {cell.day}
              </span>
              {found.slice(0, PILLS_PER_DAY).map((event) => (
                <span
                  key={eventKey(event)}
                  className={`w-full truncate rounded px-1 text-[11px] leading-4 ${
                    event.all_day ? "bg-shell-deep/60 text-text" : "bg-line/60 text-text"
                  } ${cell.inMonth ? "" : "opacity-50"}`}
                >
                  {pillTime(event, cell.isoDate)} {event.title}
                </span>
              ))}
              {found.length > PILLS_PER_DAY && (
                <span className="px-1 text-[11px] leading-4 text-muted">+{found.length - PILLS_PER_DAY}개 더</span>
              )}
            </button>
          );
        })}
      </div>
    </div>
  );
}

function pillTime(event: GoogleEvent, day: string): string {
  if (event.all_day) return "종일";
  return eventDay(event) === day ? event.start.slice(11, 16) : "계속";
}

interface DayPanelProps {
  day: string;
  events: GoogleEvent[];
  online: boolean;
  onCreate: () => void;
  actions: (event: GoogleEvent) => ReactNode;
}

function DayPanel({ day, events, online, onCreate, actions }: DayPanelProps) {
  return (
    <section aria-label="선택한 날의 일정" className="rounded-xl border border-line bg-panel">
      <header className="flex items-center justify-between gap-2 border-b border-line px-4 py-2">
        <h3 className="text-sm font-semibold">{formatEventDay(day)}</h3>
        <button
          type="button"
          disabled={!online}
          onClick={onCreate}
          aria-label="이 날에 일정 추가"
          title="이 날에 일정 추가"
          className={BUTTON}
        >
          +
        </button>
      </header>
      {events.length === 0 ? (
        <div className="p-4">
          <Empty>일정이 없습니다.</Empty>
        </div>
      ) : (
        <ul className="divide-y divide-line">
          {events.map((event) => (
            <li key={eventKey(event)} className="space-y-1 px-4 py-3 text-xs text-muted">
              <p className="tabular-nums">{formatEventTime(event)}</p>
              <p className="selectable text-sm font-medium break-words text-text">{event.title}</p>
              {event.location && <p className="selectable break-words">{event.location}</p>}
              <p>{event.calendar_name}</p>
              {event.description && (
                <p className="selectable max-h-40 overflow-y-auto break-words whitespace-pre-wrap">
                  {event.description}
                </p>
              )}
              <div className="flex items-center gap-3 pt-1">
                {event.link && (
                  <button
                    type="button"
                    onClick={() => event.link && openExternal(event.link)}
                    className="hover:text-text"
                  >
                    Google에서 열기
                  </button>
                )}
                {actions(event)}
              </div>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
