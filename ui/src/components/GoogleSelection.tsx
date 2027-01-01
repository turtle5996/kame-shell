import { useState, type ReactNode } from "react";
import { BUTTON } from "./SettingsParts";

const DANGER = `${BUTTON} border-danger/40 text-danger hover:bg-danger/10`;

export function toggled(set: ReadonlySet<string>, id: string): Set<string> {
  const next = new Set(set);
  if (!next.delete(id)) next.add(id);
  return next;
}

const DAYS = [
  [1, "오늘"],
  [7, "7일"],
  [30, "30일"],
] as const;

/** How many days of events to list. */
export const DayButtons = ({ days, onChange }: { days: number; onChange: (days: number) => void }) =>
  DAYS.map(([n, label]) => (
    <button
      key={n}
      type="button"
      aria-pressed={days === n}
      onClick={() => onChange(n)}
      className={`${BUTTON} ${days === n ? "border-shell/70 text-shell" : ""}`}
    >
      {label}
    </button>
  ));

/** The Google account was connected without the rights to change anything. */
export const ReconnectBar = ({ text, onOpenSettings }: { text: string; onOpenSettings: () => void }) => (
  <div className="flex items-center justify-between gap-2 border-b border-line bg-raised/60 px-4 py-1.5 text-xs text-muted">
    <span>{text}</span>
    <button type="button" onClick={onOpenSettings} className={BUTTON}>
      계정 설정
    </button>
  </div>
);

export const ActionErrorBar = ({ error, onClose }: { error: string; onClose: () => void }) => (
  <div className="flex items-center justify-between gap-2 border-b border-danger/30 bg-danger/10 px-4 py-1.5 text-xs text-danger">
    <span>{error}</span>
    <button type="button" onClick={onClose} className="hover:underline">
      닫기
    </button>
  </div>
);

/** "Select all" above a list; the bulk actions show once something is picked. */
export function SelectionBar({
  total,
  count,
  onAll,
  onClear,
  children,
}: {
  total: number;
  count: number;
  onAll: (all: boolean) => void;
  onClear: () => void;
  children: ReactNode;
}) {
  return (
    <div className="sticky top-0 z-10 flex flex-wrap items-center gap-1.5 border-b border-line bg-panel px-3.5 py-1.5 text-xs">
      <label className="flex items-center gap-2 py-1 text-muted">
        <input
          type="checkbox"
          checked={total > 0 && count === total}
          ref={(box) => {
            if (box) box.indeterminate = count > 0 && count < total;
          }}
          onChange={(e) => onAll(e.target.checked)}
        />
        {count > 0 ? `${count}개 선택됨` : "전체 선택"}
      </label>
      {count > 0 && (
        <div className="ml-auto flex flex-wrap items-center gap-1.5">
          {children}
          <button type="button" onClick={onClear} className="px-1.5 text-muted hover:text-text">
            선택 해제
          </button>
        </div>
      )}
    </div>
  );
}

/** Emptying a trash cannot be undone, so it is asked about first. */
export function EmptyTrashBar({
  disabled,
  hint,
  onEmpty,
}: {
  disabled: boolean;
  hint?: string;
  onEmpty: () => void;
}) {
  const [confirming, setConfirming] = useState(false);
  return (
    <div className="flex flex-wrap items-center justify-end gap-2 border-b border-line bg-panel/60 px-4 py-1.5 text-xs">
      {hint && <span className="mr-auto text-muted">{hint}</span>}
      {confirming ? (
        <>
          <span className="text-danger">휴지통을 모두 비울까요?</span>
          <button type="button" onClick={() => setConfirming(false)} className={BUTTON}>
            취소
          </button>
          <button
            type="button"
            disabled={disabled}
            onClick={() => {
              setConfirming(false);
              onEmpty();
            }}
            className={DANGER}
          >
            비우기
          </button>
        </>
      ) : (
        <button type="button" disabled={disabled} onClick={() => setConfirming(true)} className={DANGER}>
          휴지통 비우기
        </button>
      )}
    </div>
  );
}
