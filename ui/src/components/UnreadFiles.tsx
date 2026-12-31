/** How many files came in since the live box was last opened; nothing for none. */
export function UnreadFiles({ count }: { count: number }) {
  if (count === 0) return null;
  return (
    <span
      aria-label={`새 파일 ${count}개`}
      className="grid h-4 min-w-4 place-items-center rounded-full bg-shell px-1 text-[10px] leading-none font-semibold text-ink tabular-nums"
    >
      {count > 99 ? "99+" : count}
    </span>
  );
}
