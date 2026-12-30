import { useCallback, useEffect, useState, type FormEvent } from "react";
import { api } from "../api";
import type { GoogleAccount, GoogleEvent, GoogleReply } from "../types";
import { openExternal } from "./Markdown";
import {
  BUTTON,
  Card,
  CopyButton,
  Empty,
  FIELD,
  Guide,
  Labeled,
  LoadError,
  MONO_FIELD,
  OutcomeText,
  PRIMARY,
  useJob,
} from "./SettingsParts";

interface Props {
  online: boolean;
  active: boolean;
  onOpenGoogle?: () => void;
}

const POLL_MS = 2000;
/** As long as the server waits for the consent. */
const CONSENT_MS = 10 * 60 * 1000;

const COMMANDS = [
  ["kame google brief", "오늘 일정 · 안 읽은 메일 · 최근 파일"],
  ["kame google events --from 2026-01-31 --to 2026-02-06", "기간별 일정"],
  ['kame google add --title "회의" --start 2026-01-31T14:00', "일정 추가"],
  ['kame google mail "from:kim newer_than:7d"', "메일 검색"],
  ["kame google drive 보고서", "파일 검색"],
] as const;

export function GoogleSettings({ online, active, onOpenGoogle }: Props) {
  const [account, setAccount] = useState<GoogleAccount>();
  const [error, setError] = useState("");
  const load = useCallback(
    () =>
      api.googleAccount().then(
        (found) => {
          setAccount(found);
          setError("");
        },
        (e: Error) => setError(e.message),
      ),
    [],
  );
  useEffect(() => {
    if (active && online) void load();
  }, [active, online, load]);

  if (!account) {
    return (
      <Card title="Google 계정" keywords="google 구글 캘린더 드라이브 메일 gmail">
        {error ? (
          <LoadError what="Google 설정을" error={error} onRetry={() => void load()} />
        ) : (
          <Empty>{online ? "불러오는 중…" : "서버에 연결되면 표시됩니다."}</Empty>
        )}
      </Card>
    );
  }
  return (
    <>
      <AccountCard account={account} online={online} active={active} onChange={setAccount} />
      {account.connected && onOpenGoogle && (
        <Card title="캘린더 · 메일 · 드라이브" hint="사이드바의 ‘캘린더 · 메일’ 메뉴에서도 언제든 바로 확인할 수 있습니다.">
          <div className="flex items-center justify-between gap-4 px-4 py-3">
            <p className="text-xs text-muted">일정 추가·수정·삭제, 메일 검색·본문 확인, 드라이브 파일 미리보기를 지원합니다.</p>
            <button type="button" onClick={onOpenGoogle} className={PRIMARY}>
              캘린더 · 메일 열기
            </button>
          </div>
        </Card>
      )}
      {account.connected && account.calendar && <ScheduleCard online={online} active={active} />}
      {account.connected && (
        <Card title="명령어" hint="AI와 음성 비서도 같은 기능을 씁니다. “오늘 일정 브리핑해 줘”라고 말해 보세요.">
          <Guide commands={COMMANDS} />
        </Card>
      )}
    </>
  );
}

interface AccountProps extends Props {
  account: GoogleAccount;
  onChange: (account: GoogleAccount) => void;
}

function AccountCard({ account, online, active, onChange }: AccountProps) {
  // Undefined until edited, so the field follows what the server has stored.
  const [clientId, setClientId] = useState<string>();
  const [secret, setSecret] = useState("");
  const [consent, setConsent] = useState<{ url: string; until: number }>();
  const [address, setAddress] = useState("");
  const { working, outcome, run, clear } = useJob<"save" | "connect" | "finish" | "disconnect">();

  const id = (clientId ?? account.client_id ?? "").trim();
  const sameClient = id === account.client_id;
  const dirty = !sameClient || secret.trim() !== "";
  const complete = id !== "" && (secret.trim() !== "" || (sameClient && account.has_client_secret));
  const busy = !online || working !== undefined;

  // Consent is given in the browser, so the server is asked until it has it.
  useEffect(() => {
    if (!consent || !active || !online) return;
    const timer = setInterval(() => {
      if (Date.now() > consent.until) return setConsent(undefined);
      api.googleAccount().then(
        (found) => {
          if (!found.connected) return;
          onChange(found);
          setConsent(undefined);
        },
        () => {},
      );
    }, POLL_MS);
    return () => clearInterval(timer);
  }, [consent, active, online, onChange]);

  const save = async () => {
    onChange(await api.saveGoogle({ client_id: id, ...(secret.trim() && { client_secret: secret.trim() }) }));
    setClientId(undefined);
    setSecret("");
  };
  const connect = async () => {
    if (dirty) await save();
    const { url } = await api.connectGoogle();
    setAddress("");
    setConsent({ url, until: Date.now() + CONSENT_MS });
    openExternal(url);
  };
  const missing = [
    !account.calendar && "캘린더",
    !account.mail && "메일",
    account.mail && (!account.mail_modify || !account.mail_delete) && "메일 정리·삭제",
    !account.drive && "드라이브",
    account.drive && !account.drive_modify && "드라이브 정리",
  ].filter(Boolean);

  return (
    <Card
      title="Google 계정"
      keywords="google 구글 캘린더 드라이브 메일 gmail oauth 클라이언트 연결"
      hint={account.connected ? `연결됨 · ${account.email ?? "이메일 알 수 없음"}` : "연결되지 않음"}
      action={
        account.connected && (
          <button
            type="button"
            disabled={busy}
            onClick={() => void run("disconnect", async () => onChange(await api.disconnectGoogle()))}
            className={BUTTON}
          >
            {working === "disconnect" ? "해제 중…" : "연결 해제"}
          </button>
        )
      }
    >
      <form
        className="space-y-3 px-4 py-3"
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          if (complete && !busy) void run("connect", connect);
        }}
      >
        <div className="space-y-1 text-xs text-muted">
          <p>
            1.{" "}
            <button
              type="button"
              className="text-shell hover:underline"
              onClick={() => openExternal("https://console.cloud.google.com/apis/library")}
            >
              Google Cloud 콘솔
            </button>
            에서 프로젝트를 만들고 Google Calendar API, Gmail API, Google Drive API를 사용 설정합니다.
          </p>
          <p>
            2. Google 인증 플랫폼에서 앱을 등록하고(대상: 외부) 게시 상태를 “프로덕션”으로 바꿉니다. “테스트” 상태로
            두면 7일마다 연결이 끊깁니다.
          </p>
          <p>3. OAuth 클라이언트를 “데스크톱 앱” 유형으로 만들어 ID와 보안 비밀번호를 아래에 붙여 넣습니다.</p>
          <p>메일은 읽기 및 정리(별표·보관·휴지통·삭제), 드라이브는 읽기 및 정리(이동·휴지통), 캘린더는 일정 추가·변경·삭제까지 허용합니다. 정보는 메인 호스트에만 저장됩니다.</p>
        </div>
        <div className="grid grid-cols-2 gap-3">
          <Labeled label="클라이언트 ID">
            {(field) => (
              <input
                id={field}
                value={clientId ?? account.client_id ?? ""}
                onChange={(e) => {
                  setClientId(e.target.value);
                  clear();
                }}
                placeholder="….apps.googleusercontent.com"
                spellCheck={false}
                className={MONO_FIELD}
              />
            )}
          </Labeled>
          <Labeled label="클라이언트 보안 비밀번호">
            {(field) => (
              <input
                id={field}
                type="password"
                autoComplete="off"
                value={secret}
                onChange={(e) => {
                  setSecret(e.target.value);
                  clear();
                }}
                placeholder={account.has_client_secret ? "저장됨 · 바꿀 때만 입력" : "GOCSPX-…"}
                className={MONO_FIELD}
              />
            )}
          </Labeled>
        </div>
        {account.connected && missing.length > 0 && (
          <p className="text-xs text-danger">
            {missing.join(", ")} 접근이 허용되지 않았습니다. 다시 연결하면서 권한을 모두 선택하세요.
          </p>
        )}
        <div className="flex items-center gap-2">
          <OutcomeText outcome={outcome} className="min-w-0 flex-1" />
          <button type="submit" disabled={!complete || busy} className={PRIMARY}>
            {working === "connect" ? "여는 중…" : account.connected ? "다시 연결" : "Google 계정 연결"}
          </button>
        </div>
      </form>
      {consent && (
        <form
          className="space-y-2 px-4 py-3"
          onSubmit={(e: FormEvent) => {
            e.preventDefault();
            void run("finish", async () => {
              onChange(await api.finishGoogle(address.trim()));
              setConsent(undefined);
              return { ok: true, message: "연결했습니다." };
            });
          }}
        >
          <div className="flex items-center gap-2 text-xs text-muted">
            <p className="flex-1">
              브라우저에서 접근을 허용하세요. 허용한 뒤 “사이트에 연결할 수 없음”이 나오면 그 페이지의 주소를 복사해
              아래에 붙여 넣으세요.
            </p>
            <CopyButton text={consent.url} label="링크 복사" />
          </div>
          <div className="flex gap-2">
            <input
              aria-label="브라우저 주소"
              value={address}
              onChange={(e) => setAddress(e.target.value)}
              placeholder="http://127.0.0.1:7878/google/callback?…"
              spellCheck={false}
              className={MONO_FIELD}
            />
            <button type="submit" disabled={!address.includes("?") || busy} className={BUTTON}>
              {working === "finish" ? "확인 중…" : "완료"}
            </button>
          </div>
        </form>
      )}
    </Card>
  );
}

const DAYS = [
  [1, "오늘"],
  [7, "7일"],
  [30, "30일"],
] as const;

/** The day in the zone the event is given in, not in that of this device. */
const dayOf = (e: GoogleEvent) => e.start.slice(0, 10);
const dayFormat = new Intl.DateTimeFormat("ko", { month: "long", day: "numeric", weekday: "short", timeZone: "UTC" });

function timeOf(e: GoogleEvent) {
  if (e.all_day) return e.start === e.end ? "종일" : `종일 · ${e.end.slice(5).replace("-", "/")}까지`;
  const end = e.end.slice(0, 10) === dayOf(e) ? "" : `${e.end.slice(5, 10).replace("-", "/")} `;
  return `${e.start.slice(11, 16)}–${end}${e.end.slice(11, 16)}`;
}

function ScheduleCard({ online, active }: Props) {
  const [days, setDays] = useState(7);
  const [found, setFound] = useState<GoogleReply>();
  const [error, setError] = useState("");
  const [adding, setAdding] = useState(false);
  const [doomed, setDoomed] = useState<string>();
  const { working, outcome, run } = useJob<"add" | "delete">();
  const [revision, setRevision] = useState(0);
  const reload = () => setRevision((n) => n + 1);

  useEffect(() => {
    if (!active || !online) return;
    let current = true;
    const last = new Date();
    last.setDate(last.getDate() + days - 1);
    // Swedish dates are ISO dates, and those of this device rather than UTC.
    api.google({ action: "events", to: last.toLocaleDateString("sv") }).then(
      (reply) => {
        if (!current) return;
        setFound(reply);
        setError("");
      },
      (e: Error) => current && setError(e.message),
    );
    return () => {
      current = false;
    };
  }, [active, online, days, revision]);

  const add = (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const form = new FormData(e.currentTarget);
    const text = (name: string) => String(form.get(name) ?? "").trim();
    const [day, from, to] = [text("day"), text("from"), text("to")];
    void run("add", async () => {
      await api.google({
        action: "create_event",
        title: text("title"),
        start: from ? `${day}T${from}` : day,
        ...(from && to && { end: `${day}T${to}` }),
        ...(text("location") && { location: text("location") }),
      });
      setAdding(false);
      reload();
      return { ok: true, message: "일정을 추가했습니다." };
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
    <Card
      title="일정"
      keywords="스케줄 캘린더 일정 추가"
      action={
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
          <button type="button" aria-expanded={adding} onClick={() => setAdding((on) => !on)} className={BUTTON}>
            {adding ? "취소" : "일정 추가"}
          </button>
        </div>
      }
    >
      {adding && (
        <form onSubmit={add} className="space-y-3 px-4 py-3">
          <div className="grid grid-cols-2 gap-3">
            <Labeled label="제목">{(id) => <input id={id} name="title" required className={FIELD} />}</Labeled>
            <Labeled label="장소 (선택)">{(id) => <input id={id} name="location" className={FIELD} />}</Labeled>
          </div>
          <div className="grid grid-cols-3 gap-3">
            <Labeled label="날짜">{(id) => <input id={id} name="day" type="date" required className={FIELD} />}</Labeled>
            <Labeled label="시작 (비우면 종일)">{(id) => <input id={id} name="from" type="time" className={FIELD} />}</Labeled>
            <Labeled label="끝 (비우면 1시간)">{(id) => <input id={id} name="to" type="time" className={FIELD} />}</Labeled>
          </div>
          <div className="flex justify-end">
            <button type="submit" disabled={!online || working !== undefined} className={PRIMARY}>
              {working === "add" ? "추가 중…" : "추가"}
            </button>
          </div>
        </form>
      )}
      {outcome && (
        <div className="px-4 py-2">
          <OutcomeText outcome={outcome} />
        </div>
      )}
      {error ? (
        <LoadError what="일정을" error={error} onRetry={reload} />
      ) : !found ? (
        <Empty>불러오는 중…</Empty>
      ) : events.length === 0 ? (
        <Empty>일정이 없습니다.</Empty>
      ) : (
        <ul className="divide-y divide-line">
          {events.map((event, i) => {
            const key = `${event.calendar}/${event.id}`;
            return (
              <li key={key} className="flex items-center gap-4 px-4 py-2">
                <span className="w-24 shrink-0 text-xs text-muted">
                  {(i === 0 || dayOf(events[i - 1]!) !== dayOf(event)) && dayFormat.format(new Date(dayOf(event)))}
                </span>
                <span className="w-28 shrink-0 text-xs text-muted tabular-nums">{timeOf(event)}</span>
                <span className="min-w-0 flex-1">
                  <button
                    type="button"
                    disabled={!event.link}
                    onClick={() => event.link && openExternal(event.link)}
                    className="block max-w-full truncate text-left font-medium enabled:hover:underline"
                  >
                    {event.title}
                  </button>
                  <span className="block truncate text-xs text-muted">
                    {[event.location, event.calendar_name].filter(Boolean).join(" · ")}
                  </span>
                </span>
                {event.writable && (
                  <button
                    type="button"
                    disabled={!online || working !== undefined}
                    onClick={() => (doomed === key ? remove(event) : setDoomed(key))}
                    onBlur={() => setDoomed(undefined)}
                    className={`shrink-0 text-xs disabled:opacity-40 ${doomed === key ? "text-danger" : "text-muted hover:text-text"}`}
                  >
                    {doomed === key ? "정말 삭제" : "삭제"}
                  </button>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </Card>
  );
}
