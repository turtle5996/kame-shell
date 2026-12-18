import { useEffect, useId, useState } from "react";
import { api } from "../api";

/** Hands out the code that adds the connected server to another Main Host. */
export function PairCode({ online }: { online: boolean }) {
  const [code, setCode] = useState("");
  const [working, setWorking] = useState(false);
  const [copied, setCopied] = useState(false);
  const [error, setError] = useState("");
  const [open, setOpen] = useState(false);
  const previewId = useId();

  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 2500);
    return () => clearTimeout(timer);
  }, [copied]);

  const copy = async () => {
    setWorking(true);
    setCopied(false);
    setError("");
    try {
      const request = api.getPairCode().then((answer) => answer.pairing_code);
      const copying = copyText(request);
      setCode(await request);
      if (await copying) setCopied(true);
      else {
        setOpen(true);
        setError("클립보드에 복사하지 못했습니다. 아래 코드를 직접 복사하세요.");
      }
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setWorking(false);
    }
  };

  return (
    <div className="mb-3 rounded-xl border border-line bg-ink px-3 py-2.5">
      <div className="flex items-center gap-3">
        <div className="min-w-0 flex-1">
          <p className="font-medium">페어링 코드</p>
          <p className="text-xs text-muted">
            다른 컴퓨터에 붙여 넣으면 이 서버가 추가됩니다. 접속 권한이 담겨 있으니 공개하지 마세요.
          </p>
        </div>
        {code && (
          <button
            type="button"
            aria-expanded={open}
            aria-controls={previewId}
            onClick={() => setOpen(!open)}
            className="shrink-0 text-xs text-muted underline-offset-2 hover:text-text hover:underline"
          >
            {open ? "코드 숨기기" : "코드 보기"}
          </button>
        )}
        <button
          type="button"
          disabled={!online || working}
          onClick={() => void copy()}
          className="min-w-30 shrink-0 rounded-md border border-line px-3 py-1 hover:bg-line disabled:opacity-40"
        >
          <span role="status" className={copied ? "text-shell" : undefined}>
            {copied ? "복사됨!" : working ? "복사 중…" : "페어링 코드 복사"}
          </span>
        </button>
      </div>
      {error && (
        <p role="alert" className="selectable mt-2 text-xs break-words text-danger">
          ✕ {error}
        </p>
      )}
      <div id={previewId} hidden={!open || !code} className="mt-2">
        <textarea
          readOnly
          rows={2}
          aria-label="페어링 코드"
          value={code}
          onFocus={(e) => e.currentTarget.select()}
          className="block w-full resize-none rounded-lg border border-line bg-raised px-3 py-1.5 font-mono text-xs leading-5 break-all"
        />
      </div>
    </div>
  );
}

/** Says whether it worked. Never rejects, even when `text` does. */
export async function copyText(text: Promise<string>): Promise<boolean> {
  try {
    // WebKit allows this only during the click itself, so the clipboard is
    // given the promise instead of waiting for the server first.
    const blob = text.then((t) => new Blob([t], { type: "text/plain" }));
    blob.catch(() => undefined);
    await navigator.clipboard.write([new ClipboardItem({ "text/plain": blob })]);
    return true;
  } catch {
    try {
      await navigator.clipboard.writeText(await text);
      return true;
    } catch {
      return false;
    }
  }
}
