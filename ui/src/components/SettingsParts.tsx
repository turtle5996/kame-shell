import { createContext, useContext, useEffect, useId, useState, type ReactNode } from "react";
import { copyText } from "./PairCode";

/** What is typed in the search field of the settings, in lower case. */
export const SearchContext = createContext("");

export const FIELD =
  "w-full rounded-lg border border-line bg-raised px-3 py-1.5 text-xs leading-5 placeholder:text-muted disabled:opacity-50";
export const MONO_FIELD = `${FIELD} font-mono placeholder:font-sans`;
export const BUTTON =
  "shrink-0 rounded-md border border-line px-3 py-1 hover:bg-line disabled:opacity-40";
export const PRIMARY =
  "shrink-0 rounded-md bg-shell-deep px-3.5 py-1 font-semibold disabled:opacity-40";

/** The version or state of a server or AI; goes with a color such as the two below. */
export const PILL = "shrink-0 rounded-full border px-2 text-[11px] leading-4.5 whitespace-nowrap";
export const GREEN = "border-emerald-400/30 bg-emerald-400/10 text-emerald-300";
export const AMBER = "border-amber-400/30 bg-amber-400/10 text-amber-300";

export const count = new Intl.NumberFormat("ko");
export const SAVE_KEYS = /Mac/.test(navigator.userAgent) ? "⌘S" : "Ctrl+S";

/** Saves with ⌘S or Ctrl+S while `active`. */
export function useSaveShortcut(active: boolean, save: () => void) {
  useEffect(() => {
    if (!active) return;
    const onKey = (e: KeyboardEvent) => {
      // By its place on the keyboard too: Korean input turns the letter into ㄴ.
      const isS = e.code === "KeyS" || e.key.toLowerCase() === "s";
      if (!isS || !(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey) return;
      e.preventDefault();
      if (!e.repeat) save();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });
}

/** Marks the part of `text` that is being searched for. */
export function Highlight({ text }: { text: string }) {
  const query = useContext(SearchContext);
  const at = query ? text.toLowerCase().indexOf(query) : -1;
  if (at < 0) return text;
  return (
    <>
      {text.slice(0, at)}
      <mark className="rounded-sm bg-shell/35 text-text">{text.slice(at, at + query.length)}</mark>
      {text.slice(at + query.length)}
    </>
  );
}

interface CardProps {
  title: string;
  hint?: ReactNode;
  action?: ReactNode;
  /** More words that should find this card. */
  keywords?: string;
  children: ReactNode;
}

/** A titled group of rows. It lights up while the search matches it. */
export function Card({ title, hint, action, keywords = "", children }: CardProps) {
  const query = useContext(SearchContext);
  const id = useId();
  const found = query !== "" && `${title} ${keywords}`.toLowerCase().includes(query);
  return (
    <section aria-labelledby={id}>
      <div className="mb-2 flex items-end gap-3 px-1">
        <div className="min-w-0 flex-1">
          <h3 id={id} className="font-semibold">
            <Highlight text={title} />
          </h3>
          {hint && <p className="mt-0.5 text-xs text-muted">{hint}</p>}
        </div>
        {action}
      </div>
      <div
        className={`divide-y divide-line rounded-xl border bg-ink transition-[border-color,box-shadow] ${
          found ? "border-shell/70 shadow-[0_0_0_3px_rgb(77_176_140/0.14)]" : "border-line"
        }`}
      >
        {children}
      </div>
    </section>
  );
}

interface RowProps {
  title: ReactNode;
  hint?: ReactNode;
  children?: ReactNode;
}

/** One setting: what it is on the left, its control on the right. */
export function Row({ title, hint, children }: RowProps) {
  return (
    <div className="flex min-h-14 items-center gap-5 px-4 py-3">
      <div className="min-w-0 flex-1">
        <div className="font-medium">{typeof title === "string" ? <Highlight text={title} /> : title}</div>
        {hint && <div className="mt-0.5 text-xs break-words text-muted">{hint}</div>}
      </div>
      {children}
    </div>
  );
}

/** Anything in a card that is not a setting with a single control. */
export function Block({ children }: { children: ReactNode }) {
  return <div className="px-4 py-3">{children}</div>;
}

interface SwitchProps {
  label: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
}

export function Switch({ label, checked, disabled, onChange }: SwitchProps) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className="relative h-5.5 w-10 shrink-0 rounded-full bg-line transition-colors aria-checked:bg-shell disabled:opacity-40"
    >
      <span
        className={`absolute top-0.5 left-0.5 size-4.5 rounded-full bg-text transition-transform ${checked ? "translate-x-4.5" : ""}`}
      />
    </button>
  );
}

interface SegmentedProps<T extends string> {
  label: string;
  value: T;
  options: readonly (readonly [value: T, label: ReactNode])[];
  disabled?: boolean;
  onChange: (value: T) => void;
}

export function Segmented<T extends string>({ label, value, options, disabled, onChange }: SegmentedProps<T>) {
  const name = useId();
  return (
    <div
      role="radiogroup"
      aria-label={label}
      className="flex shrink-0 rounded-lg border border-line bg-panel p-0.5"
    >
      {options.map(([option, text]) => (
        <label
          key={option}
          className="cursor-pointer rounded-md px-2.5 text-xs leading-6 whitespace-nowrap text-muted hover:text-text has-checked:bg-line has-checked:text-text has-focus-visible:outline-2 has-focus-visible:outline-shell"
        >
          <input
            type="radio"
            name={name}
            className="sr-only"
            disabled={disabled}
            checked={option === value}
            onChange={() => onChange(option)}
          />
          {text}
        </label>
      ))}
    </div>
  );
}

interface LabeledProps {
  label: string;
  className?: string;
  children: (id: string) => ReactNode;
}

/** A label above its field. */
export function Labeled({ label, className, children }: LabeledProps) {
  const id = useId();
  return (
    <div className={className}>
      <label htmlFor={id} className="mb-1 block text-xs text-muted">
        {label}
      </label>
      {children(id)}
    </div>
  );
}

export interface Outcome {
  ok: boolean;
  message: string;
}

/** Runs one request at a time and keeps how it went. */
export function useJob<Name extends string>() {
  const [working, setWorking] = useState<Name>();
  const [outcome, setOutcome] = useState<Outcome>();
  const run = async (name: Name, job: () => Promise<Outcome | undefined | void>) => {
    setWorking(name);
    setOutcome(undefined);
    try {
      setOutcome((await job()) ?? undefined);
    } catch (e) {
      setOutcome({ ok: false, message: (e as Error).message });
    } finally {
      setWorking(undefined);
    }
  };
  return { working, outcome, run, clear: () => setOutcome(undefined) };
}

export function OutcomeText({ outcome, className = "" }: { outcome?: Outcome; className?: string }) {
  return (
    <p
      role="status"
      title={outcome?.message}
      className={`selectable text-xs break-words ${outcome?.ok ? "text-shell" : "text-danger"} ${className}`}
    >
      {outcome && `${outcome.ok ? "✓" : "✕"} ${outcome.message}`}
    </p>
  );
}

interface LoadErrorProps {
  what: string;
  error: string;
  onRetry: () => void;
}

export function LoadError({ what, error, onRetry }: LoadErrorProps) {
  return (
    <div role="alert" className="flex items-center gap-3 px-4 py-3">
      <p className="selectable min-w-0 flex-1 break-words text-danger">
        {what} 불러오지 못했습니다: {error}
      </p>
      <button type="button" onClick={onRetry} className={BUTTON}>
        다시 시도
      </button>
    </div>
  );
}

/** Takes the place of rows that are not there (yet). */
export function Empty({ children }: { children: ReactNode }) {
  return <p className="px-4 py-5 text-center text-muted">{children}</p>;
}

export function CopyButton({ text, label = "복사" }: { text: string; label?: string }) {
  const [result, setResult] = useState<"copied" | "failed">();
  useEffect(() => {
    if (!result) return;
    const timer = setTimeout(() => setResult(undefined), 2000);
    return () => clearTimeout(timer);
  }, [result]);
  return (
    <button
      type="button"
      disabled={!text}
      onClick={() =>
        void copyText(Promise.resolve(text)).then((ok) => setResult(ok ? "copied" : "failed"))
      }
      className="shrink-0 rounded-md border border-line px-2 text-xs leading-5.5 text-muted hover:bg-line hover:text-text disabled:opacity-40"
    >
      <span role="status" className={result === "copied" ? "text-shell" : undefined}>
        {result === "copied" ? "복사됨" : result === "failed" ? "복사 실패" : label}
      </span>
    </button>
  );
}

/** Commands to try, each with what it does. */
export function Guide({ commands }: { commands: readonly (readonly [command: string, meaning: string])[] }) {
  return (
    <ul className="divide-y divide-line">
      {commands.map(([command, meaning]) => (
        <li key={command} className="flex items-center gap-4 px-4 py-2">
          <code className="selectable min-w-0 flex-1 font-mono text-xs break-words">{command}</code>
          <span className="text-right text-xs text-muted">{meaning}</span>
          <CopyButton text={command} />
        </li>
      ))}
    </ul>
  );
}

const moment = new Intl.DateTimeFormat("ko", {
  month: "short",
  day: "numeric",
  hour: "2-digit",
  minute: "2-digit",
  hourCycle: "h23",
});

export function formatTime(iso?: string | null): string {
  const time = iso ? Date.parse(iso) : NaN;
  return Number.isNaN(time) ? "—" : moment.format(time);
}

export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  return `${value.toFixed(value < 10 ? 1 : 0)} ${units[unit]}`;
}
