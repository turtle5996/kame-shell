import type { PermissionDecision, PermissionRequest } from "../types";

interface Props {
  request: PermissionRequest;
  /** A decision is on its way to the server. */
  busy: boolean;
  error?: string;
  onDecide: (decision: PermissionDecision) => void;
}

const BUTTON = "rounded-md border px-3 py-1 disabled:opacity-40";
const CHOICES: { decision: PermissionDecision; label: string; title: string; style: string }[] = [
  {
    decision: "allow",
    label: "허용",
    title: "이번 한 번만 허용",
    style: "border-shell/50 bg-shell/15 font-semibold text-shell hover:bg-shell/25",
  },
  {
    decision: "always_allow",
    label: "항상 허용",
    title: "앞으로 이 도구는 묻지 않고 허용",
    style: "border-line hover:bg-line",
  },
  {
    decision: "deny",
    label: "거부",
    title: "이 도구의 실행을 거부",
    style: "border-transparent text-muted hover:bg-line hover:text-text",
  },
];

/** Asks whether the AI may use a tool. */
export function PermissionCard({ request, busy, error, onDecide }: Props) {
  return (
    <section
      role="group"
      aria-label={`${request.tool_name} 도구 실행 승인`}
      className="flex flex-col gap-2 rounded-lg border border-shell/40 bg-raised px-3 py-2.5 text-xs"
    >
      <div className="flex flex-wrap items-center gap-2">
        <svg
          width="16"
          height="16"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="2.25"
          strokeLinecap="round"
          strokeLinejoin="round"
          aria-hidden
          className="shrink-0 text-shell"
        >
          <path d="M12 3l7.5 2.8v5.7c0 4.4-3 7.8-7.5 9.5-4.5-1.7-7.5-5.1-7.5-9.5V5.8zM9 12l2.2 2.2L15.2 10" />
        </svg>
        <p role="status" className="font-medium">
          도구 실행 승인이 필요합니다
        </p>
        <code className="min-w-0 rounded border border-line bg-panel px-1.5 py-0.5 font-mono break-all">
          {request.tool_name}
        </code>
      </div>
      {request.prompt && (
        <p title={request.prompt} className="line-clamp-2 break-words text-muted">
          {request.prompt}
        </p>
      )}
      {error && (
        <p role="alert" className="break-words text-danger">
          처리하지 못했습니다: {error}
        </p>
      )}
      <div className="flex flex-wrap gap-2">
        {CHOICES.map(({ decision, label, title, style }) => (
          <button
            key={decision}
            type="button"
            disabled={busy}
            title={title}
            onClick={() => onDecide(decision)}
            className={`${BUTTON} ${style}`}
          >
            {label}
          </button>
        ))}
      </div>
    </section>
  );
}
