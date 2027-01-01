import { useEffect, useId, useRef, type FormEvent, type KeyboardEvent, type ReactNode } from "react";

const SUBMIT_KEY = /Mac|iP/.test(navigator.platform) ? "⌘↵" : "Ctrl ↵";

interface Props {
  title: ReactNode;
  className?: string;
  /** Selector of what has the focus at first, where `autoFocus` does not say so. */
  focus?: string;
  /** It cannot be closed meanwhile. */
  saving: boolean;
  ready: boolean;
  submitText: string;
  onSubmit: () => void;
  onClose: () => void;
  children: ReactNode;
}

/** A modal form with one button, also submitted by ⌘↵ or Ctrl ↵. */
export function FormDialog({ title, className = "modal", focus, saving, ready, submitText, onSubmit, onClose, children }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const titleId = useId();

  // A native modal dialog traps focus and makes the rest of the window inert.
  useEffect(() => {
    const el = dialog.current!;
    if (!el.open) el.showModal();
    if (focus) el.querySelector<HTMLElement>(focus)?.focus();
  }, []);

  const onKeyDown = (e: KeyboardEvent) => {
    // Nothing typed here may reach the window's own shortcuts.
    e.stopPropagation();
    const composing = e.nativeEvent.isComposing || e.keyCode === 229;
    if (e.key === "Escape") {
      if (e.defaultPrevented) return;
      e.preventDefault();
      if (!composing && !saving) onClose();
    } else if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && !composing) {
      e.preventDefault();
      onSubmit();
    }
  };

  return (
    <dialog
      ref={dialog}
      aria-labelledby={titleId}
      className={className}
      onKeyDown={onKeyDown}
      onCancel={(e) => {
        e.preventDefault();
        if (!saving) onClose();
      }}
      onPointerDown={(e) => {
        if (e.target === e.currentTarget && !saving) onClose();
      }}
    >
      <form
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          onSubmit();
        }}
      >
        <header className="flex items-center justify-between px-5 pt-4 pb-1">
          <h2 id={titleId} className="min-w-0 truncate text-[15px] font-semibold">
            {title}
          </h2>
          <button
            type="button"
            aria-label="닫기"
            title="닫기 (Esc)"
            disabled={saving}
            onClick={onClose}
            className="grid size-7 place-items-center rounded-md text-base text-muted hover:bg-line hover:text-text"
          >
            ×
          </button>
        </header>

        {children}

        <footer className="flex items-center justify-end gap-3 border-t border-line px-5 py-3">
          <kbd className="font-sans text-xs text-muted">{SUBMIT_KEY}</kbd>
          <button
            type="submit"
            disabled={!ready}
            className="rounded-lg bg-shell-deep px-4 py-1.5 font-semibold disabled:opacity-40"
          >
            {submitText}
          </button>
        </footer>
      </form>
    </dialog>
  );
}

interface ModeChoiceProps<T extends string> {
  label: string;
  /** Of the radio buttons. */
  name: string;
  options: readonly { value: T; label: string }[];
  value: T;
  disabled: boolean;
  onChange: (value: T) => void;
}

export function ModeChoice<T extends string>({ label, name, options, value, disabled, onChange }: ModeChoiceProps<T>) {
  return (
    <div role="radiogroup" aria-label={label} className="flex gap-1 rounded-lg border border-line bg-ink p-1">
      {options.map((option) => (
        <label
          key={option.value}
          className="flex-1 cursor-pointer rounded-md py-1 text-center text-muted hover:text-text has-checked:bg-line has-checked:font-semibold has-checked:text-text has-focus-visible:outline-2 has-focus-visible:outline-shell"
        >
          <input
            type="radio"
            name={name}
            className="sr-only"
            disabled={disabled}
            checked={value === option.value}
            onChange={() => onChange(option.value)}
          />
          {option.label}
        </label>
      ))}
    </div>
  );
}
