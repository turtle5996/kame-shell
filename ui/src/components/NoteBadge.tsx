/** Shows that what the user says is being written to a note, and for whom. */
export function NoteBadge({ target, className = "" }: { target?: string | null; className?: string }) {
  return (
    <span
      role="status"
      title={target ? `말씀하신 내용을 md 파일로 기록하고 있습니다 · 대상: ${target}` : "말씀하신 내용을 md 파일로 기록하고 있습니다"}
      className={`flex shrink-0 items-center gap-1.5 rounded-full border border-amber-400/40 bg-amber-400/10 px-2 py-0.5 whitespace-nowrap text-amber-300 ${className}`}
    >
      <span className="size-1.5 shrink-0 animate-pulse rounded-full bg-amber-400" />
      MD 기록 중
    </span>
  );
}
