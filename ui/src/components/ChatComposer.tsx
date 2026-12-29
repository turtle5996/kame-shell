import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
  type RefObject,
} from "react";
import { api, onEvent } from "../api";
import { insertPills, withoutPills } from "../imagePills";
import { insertMention } from "../mention";
import type { Attachment } from "../types";
import type { Chat, Queued } from "../useChat";
import { useDraft } from "../useDraft";
import { useLiveVoiceContext } from "../useLiveVoice";
import { useVoiceContext, type VoiceTarget } from "../useVoice";
import { ImageLightbox, PendingFiles } from "./Attachments";
import { ContextMenu } from "./ContextMenu";
import { MicIcon, PaperclipIcon, StopIcon } from "./Icons";
import { Chevron } from "./WorkerProgressCard";

/** What was being written already is kept above it. */
export const refillDraft = (draft: string, text: string) => (draft.trim() ? `${draft.trimEnd()}\n${text}` : text);

/**
 * Puts a text into the composer of a conversation. The composer owns its text and
 * is no child of the log, so they meet at the attachments' ref, which both have
 * and which stays the same for as long as the conversation is mounted.
 */
export const composers = new WeakMap<Chat["attachments"]["mention"], (text: string) => void>();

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
  const sendNow = () => {
    const content = serialize(draft).trim();
    clear();
    onSend?.();
    attachments.clear();
    chat.sendNow(
      content,
      files.flatMap((f) => f.uploaded ?? []),
    );
  };
  const canSendNow = !chat.cancelling && !chat.compacting && chat.ready && (!chat.busy || !!chat.session);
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
          busy={chat.busy}
          held={chat.held && !chat.busy}
          canSendNow={canSendNow}
          onEdit={chat.editQueued}
          onRemove={chat.removeQueued}
          onResume={chat.resumeQueue}
          onSendNow={(id) => {
            onSend?.();
            chat.sendQueuedNow(id);
          }}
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
              if ((e.metaKey || e.ctrlKey) && chat.busy && queueing && canSendNow) {
                sendNow();
                return;
              }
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
          <>
            <button
              key="queue"
              type="submit"
              title="응답이 끝나면 이어서 보냅니다 (Enter)"
              className="shrink-0 rounded-lg border border-shell/50 bg-shell/10 px-3 py-[7px] font-semibold text-shell hover:bg-shell/20"
            >
              대기
            </button>
            <button
              key="send-now"
              type="button"
              disabled={!canSendNow}
              onClick={sendNow}
              title="현재 응답을 중단하고 바로 보냅니다 (⌘/Ctrl+Enter)"
              className="shrink-0 rounded-lg bg-shell-deep px-3 py-2 font-semibold hover:brightness-110 disabled:opacity-40"
            >
              지금 보내기
            </button>
          </>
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
  /** Whether a reply is currently running. */
  busy: boolean;
  /** Not sent by itself, as the last reply was stopped or failed. */
  held: boolean;
  /** Whether interrupting/sending immediately is currently allowed. */
  canSendNow: boolean;
  onEdit: (id: string, content: string) => void;
  onRemove: (id: string) => void;
  onResume: () => void;
  onSendNow: (id: string) => void;
}

/** Messages that go out one after another, each once the reply before it is done. */
export function QueuedMessages({
  queue,
  busy,
  held,
  canSendNow,
  onEdit,
  onRemove,
  onResume,
  onSendNow,
}: QueuedProps) {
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
        {held ? (
          <button
            type="button"
            onClick={onResume}
            className="shrink-0 rounded-md border border-shell/50 px-2 py-0.5 text-shell hover:bg-shell/10"
          >
            이어서 보내기
          </button>
        ) : (
          !open &&
          busy &&
          queue[0] && (
            <button
              type="button"
              disabled={!canSendNow}
              title={
                queue.length > 1
                  ? "현재 응답을 중단하고 첫 번째 대기 메시지를 바로 보냅니다"
                  : "현재 응답을 중단하고 바로 보냅니다"
              }
              onClick={() => onSendNow(queue[0]!.id)}
              className="shrink-0 rounded-md border border-shell/50 px-2 py-0.5 text-shell hover:bg-shell/10 disabled:opacity-40"
            >
              지금 보내기
            </button>
          )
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
              <span className="flex shrink-0 gap-1 opacity-75 group-hover:opacity-100">
                <button
                  type="button"
                  disabled={!canSendNow}
                  title={busy ? "현재 응답을 중단하고 이 메시지를 바로 보냅니다" : "이 메시지를 바로 보냅니다"}
                  onClick={() => onSendNow(item.id)}
                  className="rounded px-1.5 text-shell hover:bg-shell/15 disabled:opacity-40"
                >
                  지금 보내기
                </button>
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
