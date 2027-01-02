interface Options {
  focus: boolean;
  characterName?: string | null;
  liveWakeMode: "name" | "context";
  hasPendingApproval: boolean;
  isTaskRunning: boolean;
}

type Intent =
  | { kind: "focus"; active: boolean }
  | { kind: "approval"; decision: "approve" | "reject" }
  | { kind: "abort" | "ignore" }
  | { kind: "cu"; goal: string }
  | { kind: "live"; text: string };

const korean = /(?:켜|열어|띄워|꺼|종료|새탭|새창|닫아|눌러|클릭|스크롤|내려|올려|적어|작성해|입력|복사|붙여넣어?|저장|검색|실행|타이핑|캡처|최소화|최대화|새로고침|전환|화면(?:을)?(?:봐|보여|확인)|창(?:을)?보여)(?:해|시켜)?(?:줘|주세요|줘요|봐|라|요|줄래|줄래요)?$/;
const english = /^(?:(?:can|could|would) you |please )*(?:open|launch|start|close|click|double[- ]click|right[- ]click|press|type|write|scroll|paste|copy|save|search|run|switch to|go to|navigate to|minimize|maximize|refresh|new tab|next tab|previous tab|(?:show|check|look at|read) (?:me )?(?:(?:my|the|this) )?(?:screen|window|desktop))\b|^(?:cmd|command|ctrl|control|alt|shift)[ +]+\w/i;

const hotkey = /^(?:컨트롤|콘트롤|커맨드|커맨드키|시프트|쉬프트|알트|옵션)(?:플러스|\+)?(?:[a-z0-9]|씨|브이|에이|에스|제트|탭|엔터|스페이스)(?:키)?$/;

export function classifyUtterance(text: string, opts: Options): Intent {
  const words = text.normalize("NFKC").trim().toLowerCase().replace(/[.!?,。！？]+$/, "").trim();
  const compact = words.replace(/\s/g, "");
  if (!compact) return { kind: "ignore" };
  if (/^(?:컴퓨터유즈집중|집중모드켜)(?:줘|주세요)?$/.test(compact)) return { kind: "focus", active: true };
  if (/^(?:집중모드꺼|집중해제)(?:해)?(?:줘|주세요)?$/.test(compact)) return { kind: "focus", active: false };
  if (opts.hasPendingApproval) {
    if (/^(?:진행해|승인|확인|응해|그래)$/.test(compact)) return { kind: "approval", decision: "approve" };
    if (/^(?:취소|거부|하지마|멈춰)$/.test(compact)) return { kind: "approval", decision: "reject" };
  }
  if (opts.isTaskRunning && /^(멈춰|중단|그만|스톱|stop)$/.test(compact)) return { kind: "abort" };
  const name = opts.characterName?.normalize("NFKC").trim().toLowerCase();
  const escaped = name?.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const wake = escaped && new RegExp(`(?:^|[^\\p{L}\\p{N}])${escaped}(?:야|아|님|씨|(?=$|[^\\p{L}\\p{N}]))`, "u");
  const command = wake ? words.replace(wake, " ").replace(/^[,\s]+|[,\s]+$/g, "") : words;
  const action = command.replace(/\s/g, "");
  if (opts.focus || hotkey.test(action) || korean.test(action) || english.test(command) || /^https?:\/\/\S+$/.test(command)) {
    return { kind: "cu", goal: text };
  }
  if (opts.liveWakeMode === "name" && wake && !wake.test(words)) return { kind: "ignore" };
  return { kind: "live", text };
}

export const silentContext = (goal: string, summary: string) =>
  `[컴퓨터 유즈 실행] 요청: ${goal} / 결과: ${summary}`;
