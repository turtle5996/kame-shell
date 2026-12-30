import { useState } from "react";
import { saveBlob } from "../finder";
import { DownloadIcon } from "./Icons";
import { BUTTON } from "./SettingsParts";

interface Props {
  name: string;
  load: () => Promise<Blob>;
  /** What the button says; "다운로드" when omitted. */
  label?: string;
  className?: string;
}

/** Saves a file that takes a request with the token of the server to read. */
export function BlobDownload({ name, load, label = "다운로드", className = BUTTON }: Props) {
  const [state, setState] = useState<"idle" | "saving" | "saved">("idle");
  const [error, setError] = useState("");

  const save = async () => {
    setState("saving");
    setError("");
    try {
      await saveBlob(await load(), name);
      setState("saved");
    } catch (e) {
      setState("idle");
      setError((e as Error).message);
    }
  };

  return (
    <button
      type="button"
      disabled={state === "saving"}
      onClick={() => void save()}
      aria-label={`${name} 다운로드`}
      title={error || `${name} 다운로드`}
      className={`inline-flex max-w-full items-center gap-1.5 ${className}`}
    >
      <DownloadIcon size={13} />
      <span className="truncate">{label}</span>
      {state === "saving" && <span className="shrink-0">· 저장 중…</span>}
      {state === "saved" && <span className="shrink-0 text-shell">· 저장됨</span>}
      {error && <span className="shrink-0 text-danger">· 실패</span>}
    </button>
  );
}
