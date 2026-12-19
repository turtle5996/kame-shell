/** A schedule picked from a time and weekdays, instead of written as cron. */
export interface PickedSchedule {
  /** Every hour at `minute`, or at `hour:minute` on `days`. */
  hourly: boolean;
  hour: number;
  minute: number;
  /** 0 is Sunday. All seven, or none, mean every day. */
  days: number[];
}

export const DAY_NAMES = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"] as const;
export const DAY_LABELS = ["일", "월", "화", "수", "목", "금", "토"] as const;

export function toCron(p: PickedSchedule): string {
  if (p.hourly) return `${p.minute} * * * *`;
  const days = [...new Set(p.days)].sort((a, b) => a - b);
  const dow = days.length === 0 || days.length === 7 ? "*" : days.map((d) => DAY_NAMES[d]).join(",");
  return `${p.minute} ${p.hour} * * ${dow}`;
}

function day(token: string): number | undefined {
  const named = DAY_NAMES.indexOf(token.toUpperCase() as (typeof DAY_NAMES)[number]);
  if (named >= 0) return named;
  if (!/^\d$/.test(token)) return undefined;
  const n = Number(token);
  return n <= 7 ? n % 7 : undefined;
}

function days(field: string): number[] | undefined {
  if (field === "*") return [0, 1, 2, 3, 4, 5, 6];
  const out = new Set<number>();
  for (const part of field.split(",")) {
    const [from = "", to = from] = part.split("-");
    let a = day(from);
    const b = day(to);
    if (a === undefined || b === undefined) return undefined;
    // `5-7` and `FRI-SUN` wrap past Saturday.
    for (let i = 0; i < 7; i++) {
      out.add(a);
      if (a === b) break;
      a = (a + 1) % 7;
    }
  }
  return [...out].sort((x, y) => x - y);
}

/** The picked form of a cron, or undefined when it needs writing by hand. */
export function fromCron(cron: string): PickedSchedule | undefined {
  const fields = cron.trim().split(/\s+/);
  const [min = "", hour = "", dom, month, dow = ""] = fields;
  if (fields.length !== 5 || dom !== "*" || month !== "*" || !/^\d+$/.test(min)) return undefined;
  const minute = Number(min);
  if (minute > 59) return undefined;
  if (hour === "*") return dow === "*" ? { hourly: true, hour: 9, minute, days: [] } : undefined;
  if (!/^\d+$/.test(hour) || Number(hour) > 23) return undefined;
  const d = days(dow);
  return d && { hourly: false, hour: Number(hour), minute, days: d };
}
