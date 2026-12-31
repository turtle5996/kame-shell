import {
  memo,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type MouseEvent,
} from "react";
import { api } from "../api";
import { splitMarkers } from "../imagePills";
import type { Attachment, Message, WorkerInfo } from "../types";
import { replyDuration, useSessionTurns, type Chat } from "../useChat";
import { isImage } from "../useAttachments";
import { formatDispatchPrompt, mergeChatTimeline, useDispatches, type Dispatch } from "../useDispatches";
import { useLiveVoiceContext } from "../useLiveVoice";
import { useVoiceContext } from "../useVoice";
import { formatElapsed, usePermissions, useWorkerChecks } from "../useWorkers";
import { ImageLightbox, MessageFiles } from "./Attachments";
import { composers } from "./ChatComposer";
import { allowsNativeMenu, ContextMenu, type ContextMenuItem } from "./ContextMenu";
import { CopyIcon, GlobeIcon, PencilIcon, RefreshIcon, VolumeIcon } from "./Icons";
import { Markdown, openExternal } from "./Markdown";
import { copyText } from "./PairCode";
import { PermissionCard } from "./PermissionCard";
import { WorkerProgressCard } from "./WorkerProgressCard";

export { Composer, LoopPill, refillDraft } from "./ChatComposer";

/** A thin ring with a gap that goes round. */
export function Spinner({ color }: { color: string }) {
  return (
    <svg width="14" height="14" viewBox="0 0 14 14" fill="none" strokeWidth="1.5" aria-hidden className="spinner shrink-0">
      <circle cx="7" cy="7" r="5.5" stroke="currentColor" opacity="0.25" />
      <path d="M7 1.5A5.5 5.5 0 0 1 12.5 7" stroke={color} strokeLinecap="round" />
    </svg>
  );
}

/** Ticks on its own, so that the conversation is not drawn again every second. */
function Elapsed({ since }: { since: number }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const tick = () => setNow(Date.now());
    tick();
    const timer = setInterval(tick, 1000);
    return () => clearInterval(timer);
  }, [since]);
  // Hidden from screen readers, which would read out every second.
  return (
    <span aria-hidden className="tabular-nums">
      {" · "}
      {formatElapsed(now - since)}
    </span>
  );
}

type MenuMessage = Pick<Message, "role" | "content" | "attachments">;

/** What the menu of a conversation can do. What is missing is not offered, what is null cannot be done right now. */
interface ChatMenuActions {
  copy: (text: string) => void;
  refill?: (text: string) => void;
  speak?: ((text: string) => void) | null;
  reset?: (() => void) | null;
  compact?: (() => void) | null;
  persona?: () => void;
}

/** The menu of a link in a message. Without `openInApp`, there is no browser of the app to show it in. */
export function linkMenuItems(
  href: string,
  { openInApp, openExternal }: { openInApp?: (url: string) => void; openExternal: (url: string) => void },
): ContextMenuItem[] {
  const web = /^https?:/i.test(href);
  const items: ContextMenuItem[] = [];
  if (web && openInApp) {
    items.push({
      label: "kame-shell 브라우저에서 열기",
      icon: <GlobeIcon size={14} />,
      onClick: () => openInApp(href),
    });
  }
  items.push({ label: web ? "기본 브라우저에서 열기" : "메일 앱에서 열기", onClick: () => openExternal(href) });
  return items;
}

/** The menu of a message, or of the space around them without a `message`. */
export function chatMenuItems(
  message: MenuMessage | undefined,
  selection: string,
  { copy, refill, speak, reset, compact, persona }: ChatMenuActions,
): ContextMenuItem[] {
  const own: ContextMenuItem[] = [];
  if (selection.trim()) {
    own.push({ label: "선택 영역 복사", icon: <CopyIcon size={14} />, onClick: () => copy(selection) });
  }
  // A message may consist of files alone.
  if (message?.content) {
    const { role, content } = message;
    const user = role === "user";
    own.push({
      label: user ? "메시지 복사" : "답변 전체 복사",
      icon: <CopyIcon size={14} />,
      onClick: () => copy(content),
    });
    const text = user ? refillText(message) : "";
    if (text && refill) {
      own.push({ label: "입력창에 다시 넣기", icon: <PencilIcon size={14} />, onClick: () => refill(text) });
    }
    if (!user && speak !== undefined) {
      own.push({
        label: "음성으로 듣기",
        icon: <VolumeIcon size={14} />,
        disabled: !speak,
        onClick: () => speak?.(content),
      });
    }
  }

  const session: ContextMenuItem[] = [];
  if (reset !== undefined) {
    session.push({
      label: "새 대화 시작",
      icon: <RefreshIcon size={14} />,
      disabled: !reset,
      onClick: () => reset?.(),
    });
  }
  if (compact !== undefined) {
    const item = { label: "대화 압축 (/compact)", disabled: !compact, onClick: () => compact?.() };
    if (message) session.unshift(item);
    else session.push(item);
  }
  if (!message && persona) session.push({ label: "AI 역할 · 메모리 편집", onClick: persona });

  return own.length > 0 && session.length > 0 ? [...own, { type: "separator" }, ...session] : [...own, ...session];
}

/** A message to be written again: its images stay behind, and so do the mentions of them. */
export function refillText({ content, attachments = [] }: Pick<Message, "content" | "attachments">): string {
  const images = attachments.filter((file) => isImage(file.mime_type)).length;
  return splitMarkers(content, images)
    .filter((part) => typeof part === "string")
    .join("")
    .trim();
}

interface MenuState {
  x: number;
  y: number;
  message?: MenuMessage;
  /** The address of the link it was asked for on. */
  href?: string;
  selection: string;
}

interface MessageMenuProps extends MenuState {
  chat: Chat;
  onReset?: () => void;
  onOpenPersona?: () => void;
  onOpenLink?: (url: string) => void;
  onCopy: (text: string) => void;
  onClose: () => void;
}

function MessageMenu(props: MessageMenuProps) {
  const { x, y, message, href, selection, chat, onReset, onOpenPersona, onOpenLink, onCopy, onClose } = props;
  const voice = useVoiceContext();
  const live = useLiveVoiceContext();
  const idle = !chat.busy && !chat.compacting && chat.messages.length > 0;
  const items = chatMenuItems(message, selection, {
    copy: onCopy,
    // Both focus the composer, so they wait until the menu has given the focus back.
    refill: (text) => void setTimeout(() => composers.get(chat.attachments.mention)?.(text)),
    reset: idle ? () => void setTimeout(onReset ?? chat.restart) : null,
    // Never into an open microphone.
    speak: voice.phase === "idle" && !live.active ? voice.speak : null,
    compact: idle && chat.session ? () => void chat.compact() : null,
    persona: onOpenPersona,
  });
  if (href) items.unshift(...linkMenuItems(href, { openInApp: onOpenLink, openExternal }), { type: "separator" });
  return <ContextMenu x={x} y={y} label={message ? "메시지 메뉴" : "대화 메뉴"} items={items} onClose={onClose} />;
}

/** The ID in the markup of the reply that is still being written. */
const PARTIAL = "partial";

/** The selected text, if any of it is in this element. */
function selectionWithin(element: Element): string {
  const selection = window.getSelection();
  if (!selection?.rangeCount || !selection.getRangeAt(0).intersectsNode(element)) return "";
  return selection.toString();
}

/** Messages shown at first, and added by each click on the button above them. */
const HISTORY_PAGE = 100;

interface LogProps {
  chat: Chat;
  color: string;
  /** Shown while the conversation is empty. */
  intro: string;
  /** False while another tab covers the conversation. */
  visible?: boolean;
  /** Whose workers are shown: null for those of every project, the session's own project when omitted. */
  projectId?: string | null;
  /** Whose dispatches are shown outside any project; the session's own node when omitted. */
  nodeId?: string;
  className: string;
  /** Starts a new conversation; without it, only the conversation itself is reset. */
  onReset?: () => void;
  /** Opens the role and memory of the AI. */
  onOpenPersona?: () => void;
  /** Shows a page in the browser of the app. */
  onOpenLink?: (url: string) => void;
  /** Shows what a worker is doing; without it, only its result unfolds in the list. */
  onOpenWorker?: (worker: WorkerInfo) => void;
}

export function MessageLog(props: LogProps) {
  const { chat, color, intro, visible = true, projectId, nodeId, className, onReset, onOpenPersona, onOpenLink, onOpenWorker } = props;
  const { messages, partial, busy, startedAt, durations, error, ready } = chat;
  const log = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);

  /** Remembered, so that a new conversation still shows them before it has its session. */
  const [sessionProject, setSessionProject] = useState<string | null>();
  if (chat.session && chat.session.project_id !== sessionProject) setSessionProject(chat.session.project_id);
  const workersOf = projectId === undefined ? sessionProject : projectId;
  const { dispatches, remove: removeDispatch } = useDispatches(
    workersOf ?? null,
    nodeId ?? chat.session?.node_id,
    visible,
    chat.clearedAt,
  );
  const dispatchSessionIds = [...new Set(dispatches.map((d) => d.sessionId))];
  const dispatchTurns = useSessionTurns(dispatchSessionIds);
  const anyDispatchBusy = dispatches.some((d) => d.busy || (d.latestUnanswered && dispatchTurns[d.sessionId]?.running));
  useWorkerChecks((busy || anyDispatchBusy) && workersOf !== undefined);

  const permissions = usePermissions({
    sessionId: chat.session?.id,
    extraSessionIds: dispatchSessionIds,
    blocked: busy || chat.compacting || !ready,
    send: chat.send,
  });

  /** The oldest message shown; those before it wait for the reader to ask. */
  const [firstId, setFirstId] = useState<string>();
  let first = messages.findIndex((m) => m.id === firstId);
  if (first < 0) {
    first = Math.max(0, messages.length - HISTORY_PAGE);
    if (messages[first]) setFirstId(messages[first]!.id);
  }
  const pagedMessages = messages.slice(first);
  const pageStart = first > 0 ? Date.parse(pagedMessages[0]?.created_at ?? "") : NaN;
  const visibleDispatches = Number.isFinite(pageStart)
    ? dispatches.filter((d) => d.busy || !d.createdAt || (Date.parse(d.createdAt) || 0) >= pageStart)
    : dispatches;
  const timeline = mergeChatTimeline(pagedMessages, visibleDispatches);
  const liveDispatchText = dispatches
    .map((d) => (d.latestUnanswered ? dispatchTurns[d.sessionId]?.text ?? "" : ""))
    .join("");
  /** Distance to the end while older messages are added above, so the reader stays in place. */
  const fromEnd = useRef<number>(undefined);
  const showOlder = () => {
    if (log.current) fromEnd.current = log.current.scrollHeight - log.current.scrollTop;
    following.current = false;
    setFirstId(messages[Math.max(0, first - HISTORY_PAGE)]!.id);
  };
  useLayoutEffect(() => {
    if (log.current && fromEnd.current !== undefined) log.current.scrollTop = log.current.scrollHeight - fromEnd.current;
    fromEnd.current = undefined;
  }, [firstId]);

  // Follow the reply unless the user has scrolled up to read.
  const following = useRef(true);
  const asked = messages.at(-1)?.role === "user";
  useLayoutEffect(() => {
    if (asked) following.current = true;
  }, [asked]);
  const follow = () => {
    const el = log.current;
    if (el && following.current) el.scrollTop = el.scrollHeight;
  };
  useLayoutEffect(follow, [messages, partial, busy, error, chat.compacting, visible, dispatches, liveDispatchText]);
  // Cards at the end come, go and unfold on their own.
  useEffect(() => {
    if (!content.current) return;
    const observer = new ResizeObserver(follow);
    observer.observe(content.current);
    return () => observer.disconnect();
  }, []);

  const [menu, setMenu] = useState<MenuState>();
  const [copyFailed, setCopyFailed] = useState(false);
  const [cancellingDispatches, setCancellingDispatches] = useState<ReadonlySet<string>>(new Set());
  const lookupMessage = (id: string | undefined): MenuMessage | undefined => {
    if (!id) return undefined;
    if (id === PARTIAL) return { role: "assistant", content: partial };
    const found = messages.find((m) => m.id === id);
    if (found) return found;
    for (const d of dispatches) {
      if (d.id === id) return { role: "user", content: formatDispatchPrompt(d.source, d.prompt).body };
      if (d.replyId === id && d.reply) return { role: "assistant", content: d.reply };
      if (id === `${PARTIAL}:${d.sessionId}` && d.latestUnanswered) {
        return { role: "assistant", content: dispatchTurns[d.sessionId]?.text ?? "" };
      }
    }
    return undefined;
  };
  const openMenu = (e: MouseEvent<HTMLDivElement>) => {
    const target = e.target as Element;
    // Text fields keep the menu of the system, and an enlarged image covers the conversation.
    if (allowsNativeMenu(target) || target.closest("dialog")) return;
    e.preventDefault();
    const id = target.closest<HTMLElement>("[data-message]")?.dataset.message;
    setMenu({
      x: e.clientX,
      y: e.clientY,
      message: lookupMessage(id),
      href: target.closest('a[target="_blank"]')?.getAttribute("href") ?? undefined,
      selection: selectionWithin(e.currentTarget),
    });
  };
  const cancelDispatch = async (sessionId: string) => {
    if (cancellingDispatches.has(sessionId)) return;
    setCancellingDispatches((prev) => new Set(prev).add(sessionId));
    try {
      await api.cancelSession(sessionId);
    } finally {
      setCancellingDispatches((prev) => {
        const next = new Set(prev);
        next.delete(sessionId);
        return next;
      });
    }
  };
  const copy = (text: string) => {
    setCopyFailed(false);
    void copyText(Promise.resolve(text)).then((ok) => setCopyFailed(!ok));
  };

  return (
    <>
      <div
        ref={log}
        onContextMenu={openMenu}
        className="selectable min-h-0 flex-1 overflow-y-auto"
        // Images take up room only once they have loaded.
        onLoadCapture={follow}
        onScroll={(e) => {
          const el = e.currentTarget;
          // Hidden, it has no size that would tell where the reader is.
          if (el.clientHeight === 0) return;
          following.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
        }}
      >
        <div ref={content} className={`flex flex-col ${className}`}>
          {ready && timeline.length === 0 && !error && <p className="text-muted">{intro}</p>}
          {first > 0 && (
            <button
              type="button"
              onClick={showOlder}
              className="self-center rounded-full border border-line px-3 py-1 text-xs text-muted hover:bg-raised hover:text-text"
            >
              이전 메시지 더 보기
            </button>
          )}
          {timeline.map((item) => {
            if (item.kind === "message") {
              const m = item.message;
              return (
                <Bubble
                  key={item.key}
                  id={m.id}
                  role={m.role}
                  content={m.content}
                  files={m.attachments}
                  color={color}
                  duration={replyDuration(durations[m.id])}
                />
              );
            }
            const d = item.dispatch;
            const turn = d.latestUnanswered ? dispatchTurns[d.sessionId] : undefined;
            const dispatchBusy = d.busy || Boolean(turn?.running);
            const dispatchPartial = dispatchBusy ? (turn?.text ?? "") : "";
            const dispatchStartedAt = dispatchBusy
              ? (turn?.startedAt ?? (d.busySince ? Date.parse(d.busySince) || Date.now() : Date.now()))
              : null;
            const dispatchError = !dispatchBusy && !d.reply ? turn?.error : undefined;
            const dispatchDuration =
              d.reply && d.createdAt && d.replyCreatedAt
                ? replyDuration(Date.parse(d.replyCreatedAt) - Date.parse(d.createdAt))
                : undefined;
            return (
              <DispatchExchange
                key={item.key}
                dispatch={d}
                color={color}
                busy={dispatchBusy}
                cancelling={cancellingDispatches.has(d.sessionId)}
                partial={dispatchPartial}
                startedAt={dispatchStartedAt}
                error={dispatchError}
                duration={dispatchDuration}
                onCancel={() => void cancelDispatch(d.sessionId)}
                onDelete={() => void removeDispatch(d)}
              />
            );
          })}
          {partial && <Bubble id={PARTIAL} role="assistant" content={partial} color={color} />}
          {(busy || chat.compacting) && (
            <p
              role="status"
              className="flex items-center gap-2 self-start rounded-full border border-line bg-raised px-3 py-0.5 text-xs text-muted"
            >
              <Spinner color={color} />
              <span>
                {chat.cancelling ? "중단하는 중" : busy ? "응답 생성 중" : "대화를 압축하는 중…"}
                {busy && startedAt !== null && <Elapsed since={startedAt} />}
              </span>
            </p>
          )}
          {error && (
            <p role="alert" className="break-words text-danger">
              {error}
            </p>
          )}
          {workersOf !== undefined && <WorkerProgressCard projectId={workersOf} onOpenWorker={onOpenWorker} />}
          {permissions.pending.map((request) => (
            <PermissionCard
              key={request.id}
              request={request}
              busy={permissions.deciding.has(request.id)}
              error={permissions.errors[request.id]}
              onDecide={(decision) => void permissions.decide(request, decision)}
            />
          ))}
        </div>
      </div>
      {copyFailed && (
        <p role="alert" className="flex shrink-0 items-center justify-center gap-1 px-4 py-1 text-xs text-danger">
          복사하지 못했습니다.
          <button type="button" aria-label="알림 닫기" onClick={() => setCopyFailed(false)} className="px-1">
            ✕
          </button>
        </p>
      )}
      {menu && (
        <MessageMenu
          {...menu}
          // Asked for elsewhere, it starts over.
          key={`${menu.x}:${menu.y}`}
          chat={chat}
          onReset={onReset}
          onOpenPersona={onOpenPersona}
          onOpenLink={onOpenLink}
          onCopy={copy}
          onClose={() => setMenu(undefined)}
        />
      )}
    </>
  );
}

/** For the header of a conversation, next to "새 대화". */
export function CompactButton({ chat }: { chat: Chat }) {
  return (
    <button
      type="button"
      onClick={() => void chat.compact()}
      disabled={chat.busy || chat.compacting || !chat.session || chat.messages.length === 0}
      title="긴 대화를 요약해 토큰 절약"
      className="rounded-md px-2 py-1 text-muted hover:bg-raised hover:text-text disabled:opacity-40"
    >
      압축
    </button>
  );
}

interface BubbleProps {
  /** Tells the menu of the conversation which message it was asked for. */
  id: string;
  role: string;
  content: string;
  files?: Attachment[];
  color: string;
  /** How long the reply took, when worth telling. */
  duration?: string;
}

interface UserTextProps {
  content: string;
  files?: Attachment[];
  onOpen: (image: Attachment) => void;
}

/** What the user wrote, with the images it mentions as pills that open them. */
export function UserText({ content, files = [], onOpen }: UserTextProps) {
  const images = files.filter((file) => isImage(file.mime_type));
  return splitMarkers(content, images.length).map((part, i) => {
    if (typeof part === "string") return part;
    const image = images[part - 1]!;
    return (
      <button key={i} type="button" onClick={() => onOpen(image)} title={`${image.name} · 크게 보기`} className="image-pill">
        이미지 #{part}
      </button>
    );
  });
}

interface DispatchExchangeProps {
  dispatch: Dispatch;
  color: string;
  busy: boolean;
  cancelling: boolean;
  partial: string;
  startedAt: number | null;
  error?: string;
  duration?: string;
  onCancel: () => void;
  onDelete: () => void;
}

/** Renders an external (`kame ask`) or voice (`Clover`) instruction and its live/completed reply inline in the chat log. */
export function DispatchExchange({
  dispatch,
  color,
  busy,
  cancelling,
  partial,
  startedAt,
  error,
  duration,
  onCancel,
  onDelete,
}: DispatchExchangeProps) {
  const { label, body } = formatDispatchPrompt(dispatch.source, dispatch.prompt);
  const isVoice = dispatch.source === "voice";
  return (
    <>
      <div
        data-message={dispatch.id}
        className={`group message flex max-w-[85%] flex-col gap-1.5 self-end rounded-lg border bg-raised px-3 py-2 ${isVoice ? "border-shell/30" : "border-line"}`}
      >
        <div className="flex items-center justify-between gap-2">
          <span
            className={`rounded-full border px-1.5 py-0.5 text-[10px] leading-none font-medium ${isVoice ? "border-shell/40 text-shell" : "border-line text-muted"}`}
          >
            {label}
          </span>
          {!busy && (
            <button
              type="button"
              aria-label="지시 삭제"
              title="삭제"
              onClick={onDelete}
              className="shrink-0 rounded px-1 text-[11px] text-muted opacity-0 transition-opacity hover:text-danger focus:opacity-100 group-hover:opacity-100"
            >
              ✕
            </button>
          )}
        </div>
        <div className="break-words whitespace-pre-wrap">{body}</div>
      </div>
      {dispatch.reply && (
        <Bubble
          id={dispatch.replyId ?? `${dispatch.id}:reply`}
          role="assistant"
          content={dispatch.reply}
          color={color}
          duration={duration}
        />
      )}
      {!dispatch.reply && partial && (
        <Bubble id={`${PARTIAL}:${dispatch.sessionId}`} role="assistant" content={partial} color={color} />
      )}
      {!dispatch.reply && busy && (
        <div
          role="status"
          className="flex items-center gap-2 self-start rounded-full border border-line bg-raised px-3 py-0.5 text-xs text-muted"
        >
          <Spinner color={color} />
          <span>
            {cancelling ? "중단하는 중" : "응답 생성 중"}
            {startedAt !== null && <Elapsed since={startedAt} />}
          </span>
          {!cancelling && (
            <button
              type="button"
              onClick={onCancel}
              className="ml-1 rounded px-1 text-[11px] text-muted hover:bg-line hover:text-text"
            >
              중단
            </button>
          )}
        </div>
      )}
      {!dispatch.reply && !busy && error && (
        <p role="alert" className="break-words text-danger">
          {error}
        </p>
      )}
    </>
  );
}

export const Bubble = memo(function Bubble({ id, role, content, files, color, duration }: BubbleProps) {
  const [opened, setOpened] = useState<Attachment>();
  const box = useRef<HTMLDivElement>(null);
  // Skipped only once measured, so scrolling up never meets a guessed height.
  useEffect(() => {
    const el = box.current!;
    const observer = new ResizeObserver(() => {
      if (el.offsetHeight === 0) return;
      el.dataset.measured = "";
      observer.disconnect();
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  const user = role === "user";
  const attached = files && files.length > 0 && (
    <>
      <MessageFiles files={files} numbered={user} onOpen={setOpened} />
      {opened && <ImageLightbox image={opened} onClose={() => setOpened(undefined)} />}
    </>
  );
  return user ? (
    <div ref={box} data-message={id} className="message flex max-w-[85%] flex-col gap-2 self-end rounded-lg bg-raised px-3 py-2">
      {attached}
      {content && (
        <div className="break-words whitespace-pre-wrap">
          <UserText content={content} files={files} onOpen={setOpened} />
        </div>
      )}
    </div>
  ) : (
    <div ref={box} data-message={id} className="message flex flex-col gap-2 border-l-2 pl-4" style={{ borderColor: color }}>
      {content && <Markdown content={content} />}
      {attached}
      {duration && (
        <span title="응답에 걸린 시간" className="self-start text-xs text-muted tabular-nums">
          <span className="sr-only">응답에 걸린 시간 </span>
          {duration}
        </span>
      )}
    </div>
  );
});
