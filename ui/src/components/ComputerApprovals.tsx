import { useRef, useState } from "react";
import type { ComputerApproval } from "../pointerBridge";
import type { Node } from "../types";

function Approval({ approval, nodeName }: { approval: ComputerApproval; nodeName: string }) {
  const { prompt, answer, dismiss } = approval;
  /** Set at once, as a second click can come before the buttons are drawn disabled. */
  const sent = useRef(false);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const send = async (action: "approve" | "reject") => {
    if (sent.current) return;
    sent.current = true;
    setSending(true);
    setError(null);
    try {
      // Once answered, the approval is gone and this with it.
      await answer(action);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      sent.current = false;
      setSending(false);
    }
  };

  return (
    <div role="alert" aria-busy={sending} className="flex items-center gap-3 rounded-xl border border-amber-400 bg-stone-900 px-4 py-3 text-sm text-white shadow-lg">
      <div className="min-w-0">
        <p className="text-xs text-white/65">{nodeName} · {dismiss ? "컴퓨터 작업 결과" : "컴퓨터 작업 승인"}</p>
        <p className="max-h-[40vh] overflow-auto break-words whitespace-pre-wrap">{prompt}</p>
        {error && <p className="mt-1 text-xs text-red-300">{error}</p>}
      </div>
      {dismiss ? (
        <button className="shrink-0" onClick={dismiss}>닫기</button>
      ) : (
        <>
          <button className="shrink-0 disabled:opacity-50" disabled={sending} onClick={() => void send("reject")}>거절</button>
          <button className="shrink-0 rounded-lg bg-amber-300 px-3 py-1 text-black disabled:opacity-50" disabled={sending} onClick={() => void send("approve")}>승인</button>
        </>
      )}
    </div>
  );
}

/** What computer tasks ask the user to approve, above everything else in the window. */
export function ComputerApprovals({ approvals, nodes }: { approvals: ComputerApproval[]; nodes: Node[] }) {
  if (approvals.length === 0) return null;
  return (
    <div className="absolute inset-x-0 top-10 z-[100] mx-auto grid w-fit max-w-[90vw] gap-2">
      {approvals.map((approval) => (
        <Approval
          key={approval.id}
          approval={approval}
          nodeName={nodes.find((n) => n.id === approval.nodeId)?.name ?? approval.nodeId}
        />
      ))}
    </div>
  );
}
