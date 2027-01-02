interface Options {
  focus: boolean;
  characterName?: string | null;
  liveWakeMode: "name" | "context";
  hasPendingApproval: boolean;
  isTaskRunning: boolean;
}

type Intent =
  | { kind: "direct_cu"; active: boolean }
  | { kind: "focus"; active: boolean }
  | { kind: "approval"; decision: "approve" | "reject" }
  | { kind: "abort" | "ignore" }
  | { kind: "cu"; goal: string }
  | { kind: "live"; text: string };

const koreanNegation = /지\s*(?:마|마요|마세요|말아(?:줘|요|줘요|주세요)?)$/;
const koreanEnd = /(?:켜|열어|띄워|꺼|종료|새탭|새창|닫아|눌러|클릭|스크롤|내려|올려|적어|작성해|입력|복사|붙여넣어?|저장|검색|실행|타이핑|캡처|최소화|최대화|새로고침|전환|화면(?:을)?(?:봐|보여|확인)|창(?:을)?보여)(?:해|시켜)?(?:주|줘|주세요|줘요|봐|라|요|줄래|줄래요)?$|써(?:줘|주|주세요|줘요|줄래|줄래요|라|봐)$/;
const koreanMidReq = /(?:^|\s)(?:눌러|클릭해|열어|띄워|닫아|스크롤해|적어|써|작성해|입력해|복사해|붙여넣어?|캡처해|최소화해|최대화해|새로고침해|타이핑해|검색해|저장해|전환해|내려|올려|켜|꺼)(?:줘|주|주고|주라|주세요|줘요|줄래|줄래요|라|봐)(?:\s|$)/;
const koreanMidGo = /(?:^|\s)(?:누르|열|닫|적|켜|끄|내리|올리|검색하|복사하|저장하|입력하|작성하|클릭하|스크롤하|새로고침하|최소화하|최대화하|캡처하|전환하)고\s+/;
const koreanMidGoTrail = /(?:^|\s)(?:누르|열|닫|적|켜|끄|내리|올리|검색하|복사하|저장하|입력하|작성하|클릭하|스크롤하|새로고침하|최소화하|최대화하|캡처하|전환하)고\s+(?:일단|그다음|그\s*다음|나서|바로|먼저|좀)$/;
const koreanImperativeEnd = /(?:줘|주세요|줘요|줄래|줄래요|라|봐)$/;
const english = /^(?:(?:can|could|would) you |please )*(?:open|launch|start|close|click|double[- ]click|right[- ]click|press|type|write|scroll|paste|copy|save|search|run|switch to|go to|navigate to|minimize|maximize|refresh|new tab|next tab|previous tab|(?:show|check|look at|read) (?:me )?(?:(?:my|the|this) )?(?:screen|window|desktop))\b|^(?:cmd|command|ctrl|control|alt|shift)[ +]+\w/i;

const hotkey = /^(?:컨트롤|콘트롤|커맨드|커맨드키|시프트|쉬프트|알트|옵션)(?:플러스|\+)?(?:[a-z0-9]|씨|브이|에이|에스|제트|탭|엔터|스페이스)(?:키)?$/;

export function classifyUtterance(text: string, opts: Options): Intent {
  const words = text.normalize("NFKC").trim().toLowerCase().replace(/[.!?,。！？]+$/, "").trim();
  const compact = words.replace(/\s/g, "");
  if (!compact) return { kind: "ignore" };
  const name = opts.characterName?.normalize("NFKC").trim().toLowerCase();
  const escaped = name?.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const wake = escaped && new RegExp(`(?:^|[^\\p{L}\\p{N}])${escaped}(?:야|아|님|씨|(?=$|[^\\p{L}\\p{N}]))`, "u");
  const command = wake ? words.replace(wake, " ").replace(/^[,\s]+|[,\s]+$/g, "") : words;
  const action = command.replace(/\s/g, "");
  if (/^(?:컴퓨터유[즈지]|음성조작|직통모드)(?:모드)?(?:좀)?(?:꺼|종료|중지|그만|끝내|해제)(?:좀)?(?:해|시켜)?(?:줘|주세요|줘요|라|요|줄래|줄래요)?$/.test(action)) {
    return { kind: "direct_cu", active: false };
  }
  if (/^(?:컴퓨터유[즈지]|음성조작|직통모드)(?:모드)?(?:좀)?(?:켜|시작|대기)(?:좀)?(?:해|시켜)?(?:줘|주세요|줘요|라|요|줄래|줄래요)?$/.test(action)) {
    return { kind: "direct_cu", active: true };
  }
  if (/^(?:(?:컴퓨터유[즈지]|음성조작|직통모드)집중(?:모드)?(?:좀)?(?:켜|시작)?|집중모드(?:좀)?(?:켜|시작))(?:좀)?(?:해|시켜)?(?:줘|주세요|줘요|라|요|줄래|줄래요)?$/.test(action)) {
    return { kind: "focus", active: true };
  }
  if (/^(?:(?:컴퓨터유[즈지]|음성조작|직통모드)?집중(?:모드)?(?:좀)?(?:꺼|해제|종료|중지|그만|끝내))(?:좀)?(?:해|시켜)?(?:줘|주세요|줘요|라|요|줄래|줄래요)?$/.test(action)) {
    return { kind: "focus", active: false };
  }
  if (opts.hasPendingApproval) {
    if (/^(?:진행해|승인|확인|응해|그래)$/.test(action)) return { kind: "approval", decision: "approve" };
    if (/^(?:취소|거부|하지마|멈춰)$/.test(action)) return { kind: "approval", decision: "reject" };
  }
  if (opts.isTaskRunning && /^(멈춰|중단|그만|스톱|stop)$/.test(action)) return { kind: "abort" };
  const isKoreanMid =
    koreanMidReq.test(command) ||
    koreanMidGoTrail.test(command) ||
    (koreanMidGo.test(command) && koreanImperativeEnd.test(action));
  const isKoreanAction = !koreanNegation.test(command) && (koreanEnd.test(action) || isKoreanMid);
  if (opts.focus || hotkey.test(action) || isKoreanAction || english.test(command) || /^https?:\/\/\S+$/.test(command)) {
    return { kind: "cu", goal: text };
  }
  if (opts.liveWakeMode === "name" && wake && !wake.test(words)) return { kind: "ignore" };
  return { kind: "live", text };
}

export const silentContext = (goal: string, summary: string) =>
  `[컴퓨터 유즈 실행] 요청: ${goal} / 결과: ${summary}`;
