import {
  memo,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type MouseEvent,
  type ReactNode,
  type RefObject,
} from "react";
import { api, onEvent } from "../api";
import { insertPills, splitMarkers, withoutPills } from "../imagePills";
import { insertMention } from "../mention";
import type { Attachment, Message } from "../types";
import { replyDuration, type Chat, type Queued } from "../useChat";
import { isImage } from "../useAttachments";
import { useDispatches } from "../useDispatches";
import { useDraft } from "../useDraft";
import { useLiveVoiceContext } from "../useLiveVoice";
import { useVoiceContext, type VoiceTarget } from "../useVoice";
import { formatElapsed, usePermissions, useWorkerChecks } from "../useWorkers";
import { ImageLightbox, MessageFiles, PendingFiles } from "./Attachments";
import { allowsNativeMenu, ContextMenu, type ContextMenuItem } from "./ContextMenu";
import { DispatchCard } from "./DispatchCard";
import { CopyIcon, GlobeIcon, MicIcon, PaperclipIcon, PencilIcon, RefreshIcon, StopIcon, VolumeIcon } from "./Icons";
import { Markdown, openExternal } from "./Markdown";
import { copyText } from "./PairCode";
import { PermissionCard } from "./PermissionCard";
import { Chevron, WorkerProgressCard } from "./WorkerProgressCard";

/** A thin ring with a gap that goes round. */
function Spinner({ color }: { color: string }) {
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

/** What was being written already is kept above it. */
export const refillDraft = (draft: string, text: string) => (draft.trim() ? `${draft.trimEnd()}\n${text}` : text);

/**
 * Puts a text into the composer of a conversation. The composer owns its text and
 * is no child of the log, so they meet at the attachments' ref, which both have
 * and which stays the same for as long as the conversation is mounted.
 */
const composers = new WeakMap<Chat["attachments"]["mention"], (text: string) => void>();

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
}

export function MessageLog(props: LogProps) {
  const { chat, color, intro, visible = true, projectId, nodeId, className, onReset, onOpenPersona, onOpenLink } = props;
  const { messages, partial, busy, startedAt, durations, error, ready } = chat;
  const log = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);

  const permissions = usePermissions({
    sessionId: chat.session?.id,
    blocked: busy || chat.compacting || !ready,
    send: chat.send,
  });
  /** Remembered, so that a new conversation still shows them before it has its session. */
  const [sessionProject, setSessionProject] = useState<string | null>();
  if (chat.session && chat.session.project_id !== sessionProject) setSessionProject(chat.session.project_id);
  const workersOf = projectId === undefined ? sessionProject : projectId;
  useWorkerChecks(busy && workersOf !== undefined);
  const { dispatches, remove: removeDispatch, clearAll: clearDispatches } = useDispatches(
    workersOf ?? null,
    nodeId ?? chat.session?.node_id,
    visible,
  );

  /** The oldest message shown; those before it wait for the reader to ask. */
  const [firstId, setFirstId] = useState<string>();
  let first = messages.findIndex((m) => m.id === firstId);
  if (first < 0) {
    first = Math.max(0, messages.length - HISTORY_PAGE);
    if (messages[first]) setFirstId(messages[first]!.id);
  }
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
  useLayoutEffect(follow, [messages, partial, busy, error, chat.compacting, visible]);
  // Cards at the end come, go and unfold on their own.
  useEffect(() => {
    if (!content.current) return;
    const observer = new ResizeObserver(follow);
    observer.observe(content.current);
    return () => observer.disconnect();
  }, []);

  const [menu, setMenu] = useState<MenuState>();
  const [copyFailed, setCopyFailed] = useState(false);
  const openMenu = (e: MouseEvent<HTMLDivElement>) => {
    const target = e.target as Element;
    // Text fields keep the menu of the system, and an enlarged image covers the conversation.
    if (allowsNativeMenu(target) || target.closest("dialog")) return;
    e.preventDefault();
    const id = target.closest<HTMLElement>("[data-message]")?.dataset.message;
    setMenu({
      x: e.clientX,
      y: e.clientY,
      message: id === PARTIAL ? { role: "assistant", content: partial } : messages.find((m) => m.id === id),
      href: target.closest('a[target="_blank"]')?.getAttribute("href") ?? undefined,
      selection: selectionWithin(e.currentTarget),
    });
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
          {ready && messages.length === 0 && !error && <p className="text-muted">{intro}</p>}
          {first > 0 && (
            <button
              type="button"
              onClick={showOlder}
              className="self-center rounded-full border border-line px-3 py-1 text-xs text-muted hover:bg-raised hover:text-text"
            >
              이전 메시지 더 보기
            </button>
          )}
          {messages.slice(first).map((m) => (
            <Bubble
              key={m.id}
              id={m.id}
              role={m.role}
              content={m.content}
              files={m.attachments}
              color={color}
              duration={replyDuration(durations[m.id])}
            />
          ))}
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
          <DispatchCard
            dispatches={dispatches}
            onDelete={(d) => void removeDispatch(d)}
            onClearAll={() => void clearDispatches()}
          />
          {workersOf !== undefined && <WorkerProgressCard projectId={workersOf} />}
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

interface ComposerProps {
  chat: Chat;
  placeholder: string;
  inputRef: RefObject<HTMLDivElement | null>;
  onSend?: () => void;
  className?: string;
  /** Keeps the unsent draft under this name when the composer goes away. */
  draftKey?: string;
}

export function Composer({ chat, placeholder, inputRef, onSend, className = "", draftKey }: ComposerProps) {
  const picker = useRef<HTMLInputElement>(null);
  const { attachments } = chat;
  const { files } = attachments;
  const [opened, setOpened] = useState<Attachment>();
  const { draft, numbers, mentioned, edit, clear, serialize, paste, onKeyDown, props } = useDraft(
    inputRef,
    files,
    (key) => setOpened(files.find((f) => f.key === key)?.uploaded),
    draftKey,
  );
  // Only once the image is gone can anything behind it have the focus.
  useEffect(() => {
    if (opened) return () => inputRef.current?.focus({ preventScroll: true });
  }, [opened, inputRef]);
  const mentionImages = (keys: number[]) =>
    edit((text, start, end) => insertPills(text, start, end, keys), { focus: true });
  useLayoutEffect(() => {
    attachments.mention.current = (path) =>
      edit((text, start) => insertMention(text, start, path), { focus: true });
    attachments.mentionImages.current = mentionImages;
    composers.set(attachments.mention, (more) =>
      edit(
        (before) => {
          const text = refillDraft(before, withoutPills(more));
          return { text, cursor: text.length };
        },
        { focus: true },
      ),
    );
  });
  const waiting = chat.busy || chat.compacting || !chat.ready || attachments.uploading;
  const empty = !draft.trim() && files.length === 0;
  const blocked = waiting || empty;
  /** Written while the AI is still at work: it waits for its turn. */
  const queueing = (chat.busy || chat.compacting) && chat.ready && !attachments.uploading && !empty;
  const send = (text: string) => {
    const content = serialize(text).trim();
    clear();
    onSend?.();
    attachments.clear();
    return chat.send(
      content,
      files.flatMap((f) => f.uploaded ?? []),
    );
  };
  const queue = () => {
    chat.enqueue(serialize(draft).trim(), files.flatMap((f) => f.uploaded ?? []));
    clear();
    attachments.clear();
  };
  const submit = () => {
    if (queueing) queue();
    else if (!blocked) void send(draft);
  };

  const voice = useVoiceContext();
  const { register } = voice;
  const form = useRef<HTMLFormElement>(null);
  const hear = useRef<VoiceTarget["hear"]>(() => null);
  const [target] = useState<VoiceTarget>(() => ({
    element: () => form.current,
    hear: (text, now) => hear.current(text, now),
  }));
  useLayoutEffect(() => {
    hear.current = (text, now) => {
      const append = (before: string) => (before.trim() ? `${before.trimEnd()} ${text}` : text);
      // What cannot be sent yet waits in the input.
      if (now && !waiting) return send(append(draft));
      edit((before) => ({ text: append(before), cursor: append(before).length }));
      return null;
    };
  });
  useEffect(() => register(target), [register, target]);
  return (
    <form
      ref={form}
      className={`flex flex-col gap-2 ${className}`}
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
    >
      {chat.queue.length > 0 && (
        <QueuedMessages
          queue={chat.queue}
          held={chat.held && !chat.busy}
          onEdit={chat.editQueued}
          onRemove={chat.removeQueued}
          onResume={chat.resumeQueue}
        />
      )}
      {files.length > 0 && (
        <PendingFiles
          files={files}
          numbers={numbers}
          mentioned={mentioned}
          onRemove={attachments.remove}
          onMove={attachments.move}
          onMention={(key) => mentionImages([key])}
        />
      )}
      {attachments.error && (
        <p role="alert" className="text-xs break-words text-danger">
          {attachments.error}
        </p>
      )}
      {voice.error && (
        <p role="alert" className="text-xs break-words text-danger">
          {voice.error}
        </p>
      )}
      {(voice.handsFreeLoop || voice.phase !== "idle" || voice.speaking) && (
        <div className="flex items-center gap-2 text-xs text-muted">
          {voice.handsFreeLoop && <LoopPill onEnd={voice.endLoop} />}
          {(voice.phase !== "idle" || (voice.handsFreeLoop && !voice.speaking)) && (
            <p role="status" className="min-w-0 truncate">
              {voice.phase === "listening"
                ? voice.interim || "듣는 중…"
                : voice.phase === "transcribing"
                  ? "음성을 글로 바꾸는 중…"
                  : chat.busy
                    ? "답변을 기다리는 중…"
                    : "곧 다시 듣습니다…"}
            </p>
          )}
          {voice.speaking && (
            <button
              type="button"
              onClick={voice.stopSpeaking}
              className="flex shrink-0 items-center gap-1.5 rounded-full border border-shell/50 bg-shell/10 px-3 py-0.5 text-shell hover:bg-shell/20"
            >
              <StopIcon size={12} /> 말하기 중단
            </button>
          )}
        </div>
      )}
      <div className="flex items-end gap-2">
        <PermissionModeButton profileId={chat.profileId} />
        <div className="relative min-w-0 flex-1">
          <div
            {...props}
            ref={inputRef}
            role="textbox"
            aria-multiline
            aria-label={placeholder}
            contentEditable
            onPaste={(e) => {
              attachments.onPaste(e);
              if (!e.defaultPrevented) paste(e);
            }}
            onKeyDown={(e) => {
              // keyCode 229: WebKit ends composition before this Enter arrives.
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              if (onKeyDown(e) || e.key !== "Enter") return;
              e.preventDefault();
              submit();
            }}
            className="composer-input w-full rounded-lg border border-line bg-panel py-2 pr-3 pl-[70px]"
          />
          {draft === "" && (
            <span
              aria-hidden
              className="pointer-events-none absolute inset-x-0 top-0 truncate border border-transparent py-2 pr-3 pl-[70px] text-muted"
            >
              {placeholder}
            </span>
          )}
          <input
            ref={picker}
            type="file"
            multiple
            hidden
            onChange={(e) => {
              attachments.add(e.target.files ?? []);
              // So the same file can be picked again.
              e.target.value = "";
            }}
          />
          <button
            type="button"
            onClick={() => picker.current?.click()}
            aria-label="파일/이미지 첨부"
            title="파일/이미지 첨부 (붙여넣기나 끌어다 놓기도 가능)"
            className="absolute bottom-1 left-1 grid size-7 place-items-center rounded-md text-muted hover:bg-raised hover:text-text"
          >
            <PaperclipIcon />
          </button>
          <MicButton target={target} />
        </div>
        {chat.busy && queueing && (
          <button
            key="queue"
            type="submit"
            title="응답이 끝나면 이어서 보냅니다"
            className="shrink-0 rounded-lg border border-shell/50 bg-shell/10 px-4 py-[7px] font-semibold text-shell hover:bg-shell/20"
          >
            대기
          </button>
        )}
        {chat.busy ? (
          <button
            key="cancel"
            type="button"
            // There is nothing to stop until the first message has its session.
            disabled={!chat.session || chat.cancelling}
            onClick={(e) => {
              // The second half of a double click on "전송" lands here.
              if (e.detail < 2) void chat.cancel();
            }}
            title="응답 생성 중단"
            className="shrink-0 rounded-lg border border-danger/50 bg-danger/10 px-4 py-[7px] font-semibold text-danger hover:bg-danger/20 disabled:opacity-40"
          >
            <span className="flex items-center gap-1.5">
              <StopIcon size={12} /> 중단
            </span>
          </button>
        ) : (
          <button
            key="send"
            type="submit"
            disabled={blocked && !queueing}
            className="shrink-0 rounded-lg bg-shell-deep px-4 py-2 font-semibold disabled:opacity-40"
          >
            전송
          </button>
        )}
      </div>
      {opened && <ImageLightbox image={opened} onClose={() => setOpened(undefined)} />}
    </form>
  );
}

type PermissionModeValue = "safe" | "accept_edits" | "auto_approve";

const PERMISSION_MODES: readonly {
  mode: PermissionModeValue;
  label: string;
  hint: string;
  icon: (size: number) => ReactNode;
}[] = [
  { mode: "safe", label: "승인 요청", hint: "허용하지 않은 도구는 먼저 묻습니다", icon: (s) => <HandIcon size={s} /> },
  {
    mode: "accept_edits",
    label: "편집 허용",
    hint: "파일 수정은 묻지 않고, 명령 실행은 묻습니다 (Claude만)",
    icon: (s) => <EditFileIcon size={s} />,
  },
  {
    mode: "auto_approve",
    label: "전체 액세스",
    hint: "모든 도구를 묻지 않고 실행합니다",
    icon: (s) => <ShieldAlertIcon size={s} />,
  },
];

/**
 * What the AI of the conversation may do without asking. It is the setting of
 * the AI, so it holds for all its conversations, on whichever server it runs.
 */
function PermissionModeButton({ profileId }: { profileId: string }) {
  /** Undefined while unknown; "" follows the server's default. */
  const [mode, setMode] = useState<string>();
  const [menu, setMenu] = useState<{ x: number; y: number }>();
  const [error, setError] = useState("");

  useEffect(() => {
    let current = true;
    setMode(undefined);
    api.getPersona(profileId).then(
      (persona) => current && setMode(persona.permission_mode ?? ""),
      () => current && setMode(""),
    );
    const stop = onEvent((event) => {
      if (event.type !== "profiles.updated") return;
      api.getPersona(profileId).then((persona) => current && setMode(persona.permission_mode ?? ""), () => undefined);
    });
    return () => {
      current = false;
      stop();
    };
  }, [profileId]);

  const choose = async (next: PermissionModeValue) => {
    const before = mode;
    setMode(next);
    setError("");
    try {
      await api.savePersona(profileId, { permission_mode: next });
    } catch (e) {
      setMode(before);
      setError((e as Error).message);
    }
  };

  const shown = PERMISSION_MODES.find((m) => m.mode === mode) ?? PERMISSION_MODES[0]!;
  const full = mode === "auto_approve";
  const label = `도구 권한: ${shown.label}${mode === "" ? " (기본)" : ""}`;
  return (
    <>
      <button
        type="button"
        aria-label={label}
        title={error ? `${label}\n바꾸지 못했습니다: ${error}` : `${label}\n${shown.hint}`}
        aria-haspopup="menu"
        disabled={mode === undefined}
        onClick={(e) => {
          const box = e.currentTarget.getBoundingClientRect();
          // Above the button, as the input is at the bottom of the window.
          setMenu({ x: box.left, y: box.top - 4 - 3 * 32 });
        }}
        className={`grid size-[38px] shrink-0 place-items-center rounded-lg border disabled:opacity-40 ${
          full
            ? "border-amber-400/50 bg-amber-400/10 text-amber-400 hover:bg-amber-400/20"
            : error
              ? "border-danger/50 text-danger"
              : "border-line text-muted hover:bg-raised hover:text-text"
        }`}
      >
        {shown.icon(16)}
      </button>
      {menu && (
        <ContextMenu
          {...menu}
          label="도구 권한"
          onClose={() => setMenu(undefined)}
          items={PERMISSION_MODES.map((m) => ({
            label: m.label,
            icon: m.icon(14),
            shortcut: m.mode === shown.mode ? "●" : undefined,
            danger: m.mode === "auto_approve",
            onClick: () => void choose(m.mode),
          }))}
        />
      )}
    </>
  );
}

function ModeIcon({ size, children }: { size: number; children: ReactNode }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.75}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
      className="shrink-0"
    >
      {children}
    </svg>
  );
}

const HandIcon = ({ size }: { size: number }) => (
  <ModeIcon size={size}>
    <path d="M8 13V5.5a1.5 1.5 0 0 1 3 0V12M11 11.5v-7a1.5 1.5 0 0 1 3 0v7M14 11.5v-5a1.5 1.5 0 0 1 3 0v7.5a7 7 0 0 1-7 7h-.5a6 6 0 0 1-5-2.7L3 15a1.6 1.6 0 0 1 2.6-1.8L8 15.5" />
  </ModeIcon>
);

const EditFileIcon = ({ size }: { size: number }) => (
  <ModeIcon size={size}>
    <path d="M13 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h4M13 3l5 5v2M13 3v5h5" />
    <path d="M19.5 13.5a1.4 1.4 0 0 1 2 2L16 21l-2.5.5.5-2.5 5.5-5.5Z" />
  </ModeIcon>
);

const ShieldAlertIcon = ({ size }: { size: number }) => (
  <ModeIcon size={size}>
    <path d="M12 3 5 6v5c0 4.5 3 8.3 7 10 4-1.7 7-5.5 7-10V6l-7-3Z" />
    <path d="M12 8v4.5M12 16h.01" />
  </ModeIcon>
);

interface QueuedProps {
  queue: Queued[];
  /** Not sent by itself, as the last reply was stopped or failed. */
  held: boolean;
  onEdit: (id: string, content: string) => void;
  onRemove: (id: string) => void;
  onResume: () => void;
}

/** Messages that go out one after another, each once the reply before it is done. */
function QueuedMessages({ queue, held, onEdit, onRemove, onResume }: QueuedProps) {
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState<{ id: string; text: string }>();
  const save = () => {
    if (!editing) return;
    const text = editing.text.trim();
    if (text) onEdit(editing.id, text);
    else onRemove(editing.id);
    setEditing(undefined);
  };
  return (
    <section aria-label="대기 중인 메시지" className="rounded-lg border border-line bg-panel/60 text-xs">
      <div className="flex items-center gap-2 px-1.5 py-1 text-muted">
        <button
          type="button"
          aria-expanded={open}
          onClick={() => {
            if (open) setEditing(undefined);
            setOpen(!open);
          }}
          className="flex min-w-0 flex-1 items-center gap-2 rounded-md px-1.5 py-0.5 text-left hover:bg-line/50"
        >
          <span className="min-w-0 truncate">
            대기 중 {queue.length}개 · {held ? "멈춤" : "응답이 끝나면 차례로 보냅니다"}
          </span>
          <span className="ml-auto shrink-0">
            <Chevron open={open} />
          </span>
        </button>
        {held && (
          <button
            type="button"
            onClick={onResume}
            className="shrink-0 rounded-md border border-shell/50 px-2 py-0.5 text-shell hover:bg-shell/10"
          >
            이어서 보내기
          </button>
        )}
      </div>
      {open && (
      <ol className="flex max-h-60 flex-col gap-1 overflow-y-auto border-t border-line p-1.5">
        {queue.map((item, i) => (
          <li key={item.id} className="group flex items-start gap-2 rounded-md bg-raised/60 px-2 py-1">
            <span className="shrink-0 pt-px text-muted tabular-nums">{i + 1}</span>
            {editing?.id === item.id ? (
              <textarea
                autoFocus
                value={editing.text}
                onChange={(e) => setEditing({ id: item.id, text: e.target.value })}
                onBlur={save}
                onKeyDown={(e) => {
                  if (e.nativeEvent.isComposing) return;
                  if (e.key === "Enter" && !e.shiftKey) {
                    e.preventDefault();
                    save();
                  } else if (e.key === "Escape") {
                    e.preventDefault();
                    e.stopPropagation();
                    setEditing(undefined);
                  }
                }}
                rows={Math.min(6, editing.text.split("\n").length)}
                aria-label={`대기 메시지 ${i + 1} 수정`}
                className="min-w-0 flex-1 resize-none rounded border border-line bg-ink px-1.5 py-0.5"
              />
            ) : (
              <p className="selectable min-w-0 flex-1 break-words whitespace-pre-wrap">
                {item.content}
                {item.files.length > 0 && <span className="text-muted"> · 첨부 {item.files.length}개</span>}
              </p>
            )}
            {editing?.id !== item.id && (
              <span className="flex shrink-0 gap-1 opacity-60 group-hover:opacity-100">
                <button
                  type="button"
                  onClick={() => setEditing({ id: item.id, text: item.content })}
                  className="rounded px-1 text-muted hover:bg-line hover:text-text"
                >
                  수정
                </button>
                <button
                  type="button"
                  aria-label={`대기 메시지 ${i + 1} 취소`}
                  title="취소"
                  onClick={() => onRemove(item.id)}
                  className="rounded px-1 text-muted hover:bg-line hover:text-danger"
                >
                  ✕
                </button>
              </span>
            )}
          </li>
        ))}
      </ol>
      )}
    </section>
  );
}

/** A press held longer than this ends the recording when it is let go. */
const HOLD_MS = 400;

/** Shown as long as the hands-free conversation goes on; a click ends it. */
export function LoopPill({ onEnd }: { onEnd: () => void }) {
  return (
    <button
      type="button"
      onClick={onEnd}
      title="클릭하거나 Esc를 누르면 연속 대화를 마칩니다"
      className="flex shrink-0 items-center gap-1.5 rounded-full border border-shell/60 bg-shell/15 px-2.5 py-0.5 font-medium text-shell hover:bg-shell/25"
    >
      <span aria-hidden className="size-1.5 animate-pulse rounded-full bg-shell" />
      연속 대화 중 · 종료
    </button>
  );
}

/**
 * A click starts and ends listening; holding it listens until it is let go. In
 * a hands-free conversation it hands over the word, or else ends it.
 */
function MicButton({ target }: { target: VoiceTarget }) {
  const voice = useVoiceContext();
  const live = useLiveVoiceContext();
  const { phase, speaking, handsFreeLoop } = voice;
  const blocked = live.active;
  const pressedAt = useRef<number | null>(null);
  const toggle = () => {
    if (blocked) return;
    if (handsFreeLoop && phase !== "listening" && !speaking) voice.endLoop();
    else if (phase === "idle") voice.startListening(target);
    else if (phase === "listening") voice.stopListening();
    else voice.cancelListening();
  };
  const release = () => {
    const held = pressedAt.current !== null && performance.now() - pressedAt.current > HOLD_MS;
    pressedAt.current = null;
    if (held) voice.stopListening();
  };
  const label = blocked
    ? "라이브 통화 중에는 음성 입력을 사용할 수 없습니다"
    : handsFreeLoop
      ? phase === "listening"
        ? "말 마치고 보내기"
        : speaking
          ? "답변을 끊고 말하기"
          : "연속 대화 종료"
      : phase === "listening" ? "듣기 마치기" : phase === "transcribing" ? "음성 변환 취소" : "음성으로 입력";
  return (
    <button
      type="button"
      disabled={blocked}
      aria-label={label}
      aria-pressed={!blocked && phase === "listening"}
      title={!blocked && phase === "idle" && !handsFreeLoop ? `${label} (클릭하거나 누른 채 말하기)` : label}
      onPointerDown={(e) => {
        if (blocked || e.button !== 0) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        if (phase === "idle") pressedAt.current = performance.now();
        toggle();
      }}
      onPointerUp={release}
      onPointerCancel={release}
      onClick={(e) => {
        // From the keyboard; the pointer was handled when it went down.
        if (e.detail === 0) toggle();
      }}
      className={`absolute bottom-1 left-9 grid size-7 touch-none place-items-center rounded-md hover:bg-raised disabled:cursor-not-allowed disabled:opacity-40 disabled:hover:bg-transparent ${
        !blocked && phase === "listening" ? "bg-danger/15 text-danger" : !blocked && handsFreeLoop ? "text-shell" : "text-muted hover:text-text"
      }`}
    >
      {!blocked && phase !== "idle" && (
        <span
          aria-hidden
          className={`pointer-events-none absolute inset-0 animate-pulse rounded-md ring-2 ${
            phase === "listening" ? "ring-danger" : "ring-shell"
          }`}
        />
      )}
      <MicIcon />
    </button>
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

const Bubble = memo(function Bubble({ id, role, content, files, color, duration }: BubbleProps) {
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
