import { useCallback, useEffect, useState, type FormEvent } from "react";
import { api } from "../api";
import { usePreferences } from "../preferences";
import type { System } from "../systems";
import type { Automation, AutomationRun, TriggerType } from "../types";
import type { Automations } from "../useAutomations";
import {
  BUTTON,
  Card,
  CopyButton,
  Empty,
  FIELD,
  Labeled,
  LoadError,
  MONO_FIELD,
  OutcomeText,
  PRIMARY,
  Segmented,
  Switch,
  formatTime,
  useJob,
} from "./SettingsParts";
import { NodeOptions } from "./TransferSettings";
import { DAY_LABELS, fromCron, toCron, type PickedSchedule } from "../cronPicker";

const TRIGGERS = [
  ["cron", "반복"],
  ["once", "한 번"],
  ["webhook", "Webhook"],
] as const satisfies readonly (readonly [TriggerType, string])[];
/** Runs listed below all automations together. */
const RECENT = 20;
const RUNNING_CHECK_MS = 5_000;

/** Cron fields are read in the zone of whoever sets them. */
const ZONE = Intl.DateTimeFormat().resolvedOptions().timeZone;

const isRunning = (run: AutomationRun) =>
  !run.finished_at && !/fail|error|done|success|complete|skip|cancel/i.test(run.status);

interface Props {
  systems: System[];
  automations: Automations;
  online: boolean;
  active: boolean;
}

export function AutomationsSettings({ systems, automations, online, active }: Props) {
  const { list, error, reload } = automations;
  const [creating, setCreating] = useState(false);
  return (
    <>
      <Card
        title="자동화 목록"
        keywords="cron once webhook 예약 반복 새 자동화"
        hint="정한 시각이나 외부 요청에 맞춰 AI가 작업을 실행합니다."
        action={
          <button
            type="button"
            aria-expanded={creating}
            onClick={() => setCreating(!creating)}
            className={creating ? BUTTON : PRIMARY}
          >
            {creating ? "취소" : "새 자동화"}
          </button>
        }
      >
        {creating && (
          <AutomationForm
            systems={systems}
            automations={automations}
            online={online}
            onDone={() => setCreating(false)}
          />
        )}
        {error && <LoadError what="자동화를" error={error} onRetry={() => void reload()} />}
        {list?.map((a) => (
          <AutomationRow key={a.id} automation={a} systems={systems} automations={automations} online={online} />
        ))}
        {!list?.length && !error && !creating && (
          <Empty>{list ? "아직 자동화가 없습니다." : online ? "불러오는 중…" : "서버에 연결되면 표시됩니다."}</Empty>
        )}
      </Card>
      <RecentRuns automations={automations} online={online} active={active} />
    </>
  );
}

interface FormProps {
  systems: System[];
  automations: Automations;
  online: boolean;
  onDone: () => void;
  /** Edits this automation instead of making a new one. */
  editing?: Automation;
}

/** An ISO time as a `datetime-local` value in local time. */
const toLocalInput = (iso?: string | null) => {
  const d = iso ? new Date(iso) : undefined;
  if (!d || Number.isNaN(d.getTime())) return "";
  return new Date(d.getTime() - d.getTimezoneOffset() * 60_000).toISOString().slice(0, 16);
};

function AutomationForm({ systems, automations, online, onDone, editing: e }: FormProps) {
  const { defaultHostId } = usePreferences();
  const [name, setName] = useState(e?.name ?? "");
  // Empty until chosen, so the defaults follow the lists.
  const [nodeId, setNodeId] = useState(e?.node_id ?? "");
  const [profileId, setProfileId] = useState(e?.ai_profile_id ?? "");
  const [trigger, setTrigger] = useState<TriggerType>(e?.trigger_type ?? "cron");
  const [cron, setCron] = useState(e?.trigger_type === "cron" ? (e.schedule ?? "") : "0 9 * * *");
  const [once, setOnce] = useState(e?.trigger_type === "once" ? toLocalInput(e.schedule) : "");
  const [prompt, setPrompt] = useState(e?.prompt ?? "");
  const [notify, setNotify] = useState(e?.notify_discord ?? false);
  const { working, outcome, run, clear } = useJob<"save">();

  const system =
    systems.find((s) => s.node.id === nodeId) ?? systems.find((s) => s.node.id === defaultHostId) ?? systems[0];
  const ais = system ? (system.sun ? [system.sun, ...system.planets] : system.planets) : [];
  const profile = ais.find((p) => p.id === profileId) ?? ais[0];
  const scheduled = trigger === "webhook" || (trigger === "cron" ? cron.trim() !== "" : once !== "");
  const ready = Boolean(online && name.trim() && prompt.trim() && profile && scheduled) && !working;

  const create = () =>
    run("save", async () => {
      const at = new Date(once);
      if (trigger === "once" && !(at.getTime() > Date.now())) {
        return { ok: false, message: "실행 시각은 지금보다 뒤여야 합니다." };
      }
      const fields = {
        name: name.trim(),
        node_id: system!.node.id,
        ai_profile_id: profile!.id,
        trigger_type: trigger,
        ...(trigger === "cron" && { schedule: cron.trim() }),
        ...(trigger === "once" && { schedule: at.toISOString() }),
        prompt: prompt.trim(),
        notify_discord: notify,
        timezone: ZONE,
      };
      if (e) await automations.update(e.id, fields);
      else await automations.create({ ...fields, enabled: true });
      onDone();
    });

  return (
    <form
      aria-label={e ? `${e.name} 수정` : "새 자동화"}
      className="space-y-3 px-4 py-4"
      onChange={clear}
      onSubmit={(e: FormEvent) => {
        e.preventDefault();
        if (ready) void create();
      }}
    >
      <Labeled label="이름">
        {(id) => (
          <input
            id={id}
            autoFocus
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="예: 아침 서버 점검"
            className={FIELD}
          />
        )}
      </Labeled>
      <div className="grid grid-cols-2 gap-3">
        <Labeled label="실행할 서버">
          {(id) => (
            <select id={id} value={system?.node.id} onChange={(e) => setNodeId(e.target.value)} className={FIELD}>
              <NodeOptions nodes={systems.map((s) => s.node)} />
            </select>
          )}
        </Labeled>
        <Labeled label="AI">
          {(id) => (
            <select
              id={id}
              value={profile?.id ?? ""}
              disabled={ais.length === 0}
              onChange={(e) => setProfileId(e.target.value)}
              className={FIELD}
            >
              {ais.length === 0 && <option value="">이 서버에 AI가 없습니다</option>}
              {ais.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          )}
        </Labeled>
      </div>
      <div>
        <p className="mb-1 text-xs text-muted">실행 조건</p>
        <div className="flex items-start gap-3">
          <Segmented label="실행 조건" value={trigger} options={TRIGGERS} onChange={setTrigger} />
          <div className="min-w-0 flex-1">
            {trigger === "cron" && (
              <CronPicker cron={cron} onChange={setCron} />
            )}
            {trigger === "once" && (
              <>
                <input
                  type="datetime-local"
                  aria-label="실행 시각"
                  value={once}
                  onChange={(e) => setOnce(e.target.value)}
                  className={FIELD}
                />
                <p className="mt-1 text-xs text-muted">실행이 끝나면 목록에서 자동으로 삭제됩니다.</p>
              </>
            )}
            {trigger === "webhook" && (
              <p className="py-1.5 text-xs text-muted">만들면 외부 서비스에 등록할 주소가 표시됩니다.</p>
            )}
          </div>
        </div>
      </div>
      <Labeled label="프롬프트">
        {(id) => (
          <textarea
            id={id}
            rows={4}
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            placeholder="AI에게 시킬 일을 적으세요"
            className={`${FIELD} block resize-y`}
          />
        )}
      </Labeled>
      <div className="flex items-center gap-3">
        <label className="flex shrink-0 cursor-pointer items-center gap-2 text-xs">
          <input
            type="checkbox"
            checked={notify}
            onChange={(e) => setNotify(e.target.checked)}
            className="accent-shell"
          />
          결과를 Discord로 알림
        </label>
        <OutcomeText outcome={outcome} className="min-w-0 flex-1" />
        {e && (
          <button type="button" onClick={onDone} className={BUTTON}>
            취소
          </button>
        )}
        <button type="submit" disabled={!ready} className={PRIMARY}>
          {e ? (working ? "저장 중…" : "저장") : working ? "만드는 중…" : "만들기"}
        </button>
      </div>
    </form>
  );
}

const CHIP =
  "rounded-full border border-line px-2.5 text-xs leading-5.5 text-muted hover:text-text aria-pressed:border-shell aria-pressed:text-shell";
const pad = (n: number) => String(n).padStart(2, "0");

/** Picks a time and weekdays; cron by hand only when asked for. */
function CronPicker({ cron, onChange }: { cron: string; onChange: (cron: string) => void }) {
  const picked = fromCron(cron);
  const [manual, setManual] = useState(!picked);
  if (manual || !picked) {
    return (
      <>
        <input
          aria-label="Cron 식"
          value={cron}
          onChange={(e) => onChange(e.target.value)}
          placeholder="분 시 일 월 요일"
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          className={MONO_FIELD}
        />
        <p className="mt-1 text-xs text-muted">
          {ZONE} 시간 기준 ·{" "}
          <button
            type="button"
            className="underline hover:text-text"
            onClick={() => {
              if (!fromCron(cron)) onChange("0 9 * * *");
              setManual(false);
            }}
          >
            시간 고르기로
          </button>
        </p>
      </>
    );
  }
  const set = (change: Partial<PickedSchedule>) => onChange(toCron({ ...picked, ...change }));
  const everyDay = picked.days.length === 7;
  return (
    <>
      <div className="flex flex-wrap items-center gap-1.5">
        <button type="button" aria-pressed={picked.hourly} onClick={() => set({ hourly: true })} className={CHIP}>
          매시간
        </button>
        <button
          type="button"
          aria-pressed={!picked.hourly && everyDay}
          onClick={() => set({ hourly: false, days: [0, 1, 2, 3, 4, 5, 6] })}
          className={CHIP}
        >
          매일
        </button>
        <span className="mx-0.5 h-4 border-l border-line" />
        {DAY_LABELS.map((label, d) => (
          <button
            key={label}
            type="button"
            aria-pressed={!picked.hourly && !everyDay && picked.days.includes(d)}
            onClick={() => {
              const from = picked.hourly || everyDay ? [] : picked.days;
              const days = from.includes(d) ? from.filter((x) => x !== d) : [...from, d];
              set({ hourly: false, days: days.length ? days : [0, 1, 2, 3, 4, 5, 6] });
            }}
            className={`${CHIP} px-2`}
          >
            {label}
          </button>
        ))}
      </div>
      <div className="mt-1.5 flex items-center gap-2 text-xs text-muted">
        {picked.hourly ? (
          <label className="flex items-center gap-1.5">
            매시
            <div className="w-24">
              <select
                aria-label="분"
                value={picked.minute}
                onChange={(e) => set({ minute: Number(e.target.value) })}
                className={FIELD}
              >
                {Array.from({ length: 12 }, (_, i) => i * 5)
                  .concat(picked.minute % 5 ? [picked.minute] : [])
                  .sort((a, b) => a - b)
                  .map((m) => (
                    <option key={m} value={m}>
                      {pad(m)}분
                    </option>
                  ))}
              </select>
            </div>
          </label>
        ) : (
          <div className="w-32">
            <input
              type="time"
              aria-label="실행 시각"
              value={`${pad(picked.hour)}:${pad(picked.minute)}`}
              onChange={(e) => {
                const [h, m] = e.target.value.split(":").map(Number);
                if (!Number.isNaN(h) && !Number.isNaN(m)) set({ hour: h, minute: m });
              }}
              className={FIELD}
            />
          </div>
        )}
        <span>{ZONE} 시간 기준</span>
        <button type="button" className="ml-auto underline hover:text-text" onClick={() => setManual(true)}>
          직접 입력
        </button>
      </div>
    </>
  );
}

interface RowProps {
  automation: Automation;
  systems: System[];
  automations: Automations;
  online: boolean;
}

function AutomationRow({ automation: a, systems, automations, online }: RowProps) {
  const [confirming, setConfirming] = useState(false);
  const [editing, setEditing] = useState(false);
  const { working, outcome, run } = useJob<"toggle" | "run" | "delete">();
  const busy = !online || working !== undefined;
  const system = systems.find((s) => s.node.id === a.node_id);
  const profile = systems
    .flatMap((s) => (s.sun ? [s.sun, ...s.planets] : s.planets))
    .find((p) => p.id === a.ai_profile_id);
  const when =
    a.trigger_type === "webhook"
      ? "Webhook 요청"
      : a.trigger_type === "once"
        ? `한 번 · ${formatTime(a.schedule)}`
        : `반복 · ${a.schedule ?? ""}${a.timezone === ZONE ? "" : ` (${a.timezone ?? "서버 시간"})`}`;

  if (editing) {
    return (
      <AutomationForm
        systems={systems}
        automations={automations}
        online={online}
        editing={a}
        onDone={() => setEditing(false)}
      />
    );
  }

  return (
    <div className="px-4 py-3">
      <div className="flex items-center gap-2">
        <div className="min-w-0 flex-1">
          <p className={`truncate font-medium ${a.enabled ? "" : "text-muted"}`}>{a.name}</p>
          <p className="truncate text-xs text-muted">
            {system?.node.name ?? a.node_id} · {profile?.name ?? a.ai_profile_id} · {when}
            {a.notify_discord && " · Discord 알림"}
          </p>
        </div>
        {confirming ? (
          <>
            <span className="shrink-0 text-xs">삭제할까요?</span>
            <button
              type="button"
              autoFocus
              disabled={working !== undefined}
              onClick={() => setConfirming(false)}
              className={BUTTON}
            >
              취소
            </button>
          </>
        ) : (
          <>
            <button type="button" disabled={busy} onClick={() => setEditing(true)} className={BUTTON}>
              수정
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() =>
                void run("run", async () => {
                  const { status } = await automations.runNow(a.id);
                  return /fail|error/i.test(status)
                    ? {
                        ok: false,
                        message: "실행하지 못했습니다. 아래 실행 기록을 확인하세요.",
                      }
                    : {
                        ok: true,
                        message: "실행했습니다. 결과는 아래 실행 기록에 표시됩니다.",
                      };
                })
              }
              className={BUTTON}
            >
              {working === "run" ? "실행 중…" : "지금 실행"}
            </button>
          </>
        )}
        <button
          type="button"
          disabled={busy}
          aria-label={`${a.name} 삭제`}
          onClick={() =>
            confirming
              ? void run("delete", () => automations.remove(a.id)).then(() => setConfirming(false))
              : setConfirming(true)
          }
          className={`${BUTTON} text-danger`}
        >
          {working === "delete" ? "삭제 중…" : "삭제"}
        </button>
        {!confirming && (
          <span className="ml-1 flex">
            <Switch
              label={`${a.name} 켜기`}
              checked={a.enabled}
              disabled={busy}
              onChange={(enabled) => void run("toggle", () => automations.update(a.id, { enabled }))}
            />
          </span>
        )}
      </div>
      <p className="selectable mt-1.5 line-clamp-2 text-xs break-words">{a.prompt}</p>
      {a.trigger_type === "webhook" && <HookUrl id={a.id} />}
      <p className="mt-1 text-xs text-muted tabular-nums">
        마지막 실행 {formatTime(a.last_run_at)}
        {a.trigger_type !== "webhook" && a.enabled && ` · 다음 실행 ${formatTime(a.next_run_at)}`}
      </p>
      <OutcomeText outcome={outcome} className="mt-1 empty:hidden" />
    </div>
  );
}

function HookUrl({ id }: { id: string }) {
  const [url, setUrl] = useState("");
  useEffect(() => {
    api.hookUrl(id).then(setUrl, () => undefined);
  }, [id]);
  return (
    <div className="mt-2 flex items-center gap-2 rounded-lg border border-line bg-raised py-1 pr-1 pl-3">
      <span className="text-xs text-muted">POST</span>
      <code className="selectable min-w-0 flex-1 truncate font-mono text-xs" title={url}>
        {url}
      </code>
      <CopyButton text={url} label="주소 복사" />
    </div>
  );
}

type RecentProps = Pick<Props, "automations" | "online" | "active">;

function RecentRuns({ automations, online, active }: RecentProps) {
  const { list, runCount } = automations;
  const [runs, setRuns] = useState<AutomationRun[]>();
  const [error, setError] = useState("");
  const ids = list?.map((a) => a.id).join("\n");

  const load = useCallback(async () => {
    if (ids === undefined) return;
    try {
      const all = await Promise.all(ids.split("\n").filter(Boolean).map(api.automationRuns));
      setRuns(
        all
          .flat()
          .sort((a, b) => Date.parse(b.started_at) - Date.parse(a.started_at))
          .slice(0, RECENT),
      );
      setError("");
    } catch (e) {
      setError((e as Error).message);
    }
  }, [ids]);
  useEffect(() => {
    if (active && online) void load();
  }, [active, online, load, runCount]);

  // Nothing announces the end of a run, so an unfinished one is looked at again.
  const waiting = active && online && (runs?.some(isRunning) ?? false);
  useEffect(() => {
    if (!waiting) return;
    const timer = setInterval(() => void load(), RUNNING_CHECK_MS);
    return () => clearInterval(timer);
  }, [waiting, load]);

  return (
    <Card
      title="최근 실행"
      keywords="기록 로그 runs"
      action={
        <button type="button" disabled={!online} onClick={() => void load()} className={BUTTON}>
          새로고침
        </button>
      }
    >
      {error && <LoadError what="실행 기록을" error={error} onRetry={() => void load()} />}
      {runs?.length ? (
        <ul className="divide-y divide-line">
          {runs.map((run) => (
            <li key={run.id} className="px-4 py-2.5">
              <div className="flex items-baseline gap-3">
                <span className="min-w-0 flex-1 truncate font-medium">
                  {list?.find((a) => a.id === run.automation_id)?.name ?? run.automation_id}
                </span>
                <RunStatus run={run} />
                <span className="shrink-0 text-xs text-muted tabular-nums">{formatTime(run.started_at)}</span>
              </div>
              {run.output_summary && (
                <p className="selectable mt-0.5 line-clamp-3 text-xs break-words text-muted">{run.output_summary}</p>
              )}
            </li>
          ))}
        </ul>
      ) : (
        !error && <Empty>아직 실행한 기록이 없습니다.</Empty>
      )}
    </Card>
  );
}

function RunStatus({ run }: { run: AutomationRun }) {
  const failed = /fail|error/i.test(run.status);
  const text = isRunning(run) ? "실행 중" : failed ? "실패" : /skip|cancel/i.test(run.status) ? "건너뜀" : "완료";
  return (
    <span className={`shrink-0 text-xs ${failed ? "text-danger" : text === "완료" ? "text-shell" : "text-muted"}`}>
      {text}
    </span>
  );
}
