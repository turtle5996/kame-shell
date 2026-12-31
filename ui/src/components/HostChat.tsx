import { useLayoutEffect, useRef, useState, useSyncExternalStore, type PointerEvent, type RefObject } from "react";
import type { AiProfile, WorkerInfo } from "../types";
import { useChat } from "../useChat";
import { RoleBadge } from "./Badge";
import { CompactButton, Composer, MessageLog } from "./Chat";
import { ModelSwitcher } from "./ModelSwitcher";

interface Props {
  /** The AI that answers for the server until another one is chosen. */
  profile: AiProfile;
  profiles: AiProfile[];
  /** The server this chat belongs to. */
  nodeId?: string;
  hostName: string;
  /** Who the message goes to. */
  recipient: string;
  /** False while a workspace covers the hub, or another server is showing. */
  active: boolean;
  open: boolean;
  onToggle: (open: boolean) => void;
  /** Opens the role and memory of an AI in the settings. */
  onPersona: (profileId: string) => void;
  /** Shows a page in the Chromium of a node, next to the chat with this AI. */
  onOpenLink: (url: string, profileId: string, nodeId?: string) => void;
  /** Shows a worker next to the chat of its project, or else with this AI. */
  onOpenWorker: (worker: WorkerInfo, profileId: string) => void;
  inputRef: RefObject<HTMLDivElement | null>;
}

const HEIGHT_KEY = "kame.hostChatHeight";
const WIDTH_KEY = "kame.hostChatWidth";
const DEFAULT_HEIGHT = 320;
const MIN_HEIGHT = 180;

const clampHeight = (height: number) =>
  Math.round(Math.min(Math.max(height, MIN_HEIGHT), Math.max(260, Math.floor(window.innerHeight * 0.78))));

/** Narrowest and widest the card can be made; a small window only limits what is shown. */
const DEFAULT_WIDTH = 680;
const MIN_WIDTH = 440;
const MAX_WIDTH = 1280;
/** Space beside the card, as the padding of `.host-chat`. */
const SIDES = 32;

/** The width of the card in a hub this wide. */
export const clampChatWidth = (width: number, container: number) =>
  Math.round(Math.max(MIN_WIDTH, Math.min(width, MAX_WIDTH, container - SIDES)));

/** The card stays centered, so both edges move when one (-1: left, 1: right) is dragged by `dx`. */
export const draggedChatWidth = (width: number, dx: number, edge: -1 | 1, container: number) =>
  clampChatWidth(width + edge * dx * 2, container);

/** A size the user chose, shared by the chats of all servers. */
function storedSize(key: string, initial: number) {
  let size = initial;
  try {
    const stored = Number(localStorage.getItem(key));
    if (Number.isFinite(stored) && stored > 0) size = stored;
  } catch {
    // Without storage it starts as it is by default.
  }
  const listeners = new Set<() => void>();
  return {
    get: () => size,
    set: (next: number) => {
      size = next;
      listeners.forEach((listener) => listener());
    },
    save: () => {
      try {
        localStorage.setItem(key, String(size));
      } catch {
        // Without storage it lasts until the window closes.
      }
    },
    /** Also when the window changes, which may limit it. */
    subscribe: (listener: () => void) => {
      listeners.add(listener);
      window.addEventListener("resize", listener);
      return () => {
        listeners.delete(listener);
        window.removeEventListener("resize", listener);
      };
    },
  };
}

const chatHeight = storedSize(HEIGHT_KEY, DEFAULT_HEIGHT);
const chatWidth = storedSize(WIDTH_KEY, DEFAULT_WIDTH);

/** Height of the open chat log, for the hub to stay clear of. Follows the drag. */
export const useHostChatHeight = () =>
  useSyncExternalStore(chatHeight.subscribe, () => clampHeight(chatHeight.get()));

/** Talks to a server's main AI straight from the hub. */
export function HostChat(props: Props) {
  const { profile: entry, profiles, nodeId, hostName, recipient, active, open, onToggle, onPersona, onOpenLink, onOpenWorker, inputRef } = props;
  const chat = useChat(entry.id, null, active);
  const profile = profiles.find((p) => p.id === chat.session?.ai_profile_id) ?? entry;
  const aiNodeId = chat.session?.node_id ?? profile.default_node_id ?? nodeId;

  // Closed, the log stays until it has folded away.
  const [wasOpen, setWasOpen] = useState(open);
  const [closing, setClosing] = useState(false);
  if (open !== wasOpen) {
    setWasOpen(open);
    setClosing(!open);
  }

  const height = useHostChatHeight();
  const panel = useRef<HTMLDivElement>(null);
  const drag = useRef<{ y: number; height: number } | null>(null);
  /** Whether the newest message was in view when the resize began. */
  const atEnd = useRef(false);
  const noteEnd = () => {
    const log = panel.current?.lastElementChild;
    atEnd.current = Boolean(log && log.scrollHeight - log.scrollTop - log.clientHeight < 40);
  };

  // Keep the newest message in view while the log shrinks.
  useLayoutEffect(() => {
    const log = panel.current?.lastElementChild;
    if (log && atEnd.current) log.scrollTop = log.scrollHeight;
  }, [height]);

  const startResize = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || !panel.current) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    // The shown height: a tall draft can leave the log less than it asked for.
    drag.current = { y: e.clientY, height: panel.current.offsetHeight };
    noteEnd();
  };
  const resize = (e: PointerEvent<HTMLDivElement>) => {
    if (!drag.current) return;
    chatHeight.set(clampHeight(drag.current.height + drag.current.y - e.clientY));
  };
  const endResize = () => {
    if (!drag.current) return;
    drag.current = null;
    atEnd.current = false;
    chatHeight.save();
  };
  const resetHeight = () => {
    noteEnd();
    chatHeight.set(DEFAULT_HEIGHT);
    chatHeight.save();
  };

  const width = useSyncExternalStore(chatWidth.subscribe, chatWidth.get);
  const sideDrag = useRef<{ x: number; width: number; container: number } | null>(null);
  const startWiden = (e: PointerEvent<HTMLDivElement>) => {
    const card = e.currentTarget.parentElement;
    if (e.button !== 0 || !card?.parentElement) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    // The shown width: a small window can leave the card less than it asked for.
    sideDrag.current = { x: e.clientX, width: card.offsetWidth, container: card.parentElement.clientWidth };
  };
  const widen = (e: PointerEvent<HTMLDivElement>, edge: -1 | 1) => {
    const from = sideDrag.current;
    if (from) chatWidth.set(draggedChatWidth(from.width, e.clientX - from.x, edge, from.container));
  };
  const endWiden = () => {
    if (!sideDrag.current) return;
    sideDrag.current = null;
    chatWidth.save();
  };
  const resetWidth = () => {
    chatWidth.set(DEFAULT_WIDTH);
    chatWidth.save();
  };

  return (
    <section className="host-chat" data-hidden={!active} aria-label={`${recipient} 대화`}>
      <div
        {...chat.attachments.dropZone}
        data-dragging={chat.attachments.dragging}
        style={{ width: Math.max(MIN_WIDTH, Math.min(width, MAX_WIDTH)) }}
        className="drop-zone pointer-events-auto flex min-h-0 max-w-full flex-col rounded-2xl border border-line bg-panel/95 shadow-2xl shadow-black/60"
      >
        {([-1, 1] as const).map((edge) => (
          <div
            key={edge}
            role="separator"
            aria-orientation="vertical"
            aria-label="대화 너비 조절"
            title="드래그하여 너비 조절 · 더블클릭하면 기본 너비"
            onPointerDown={startWiden}
            onPointerMove={(e) => widen(e, edge)}
            onPointerUp={endWiden}
            onPointerCancel={endWiden}
            onDoubleClick={resetWidth}
            className={`group absolute inset-y-3 z-10 grid w-2.5 cursor-ew-resize touch-none place-items-center select-none ${
              edge < 0 ? "-left-[5px]" : "-right-[5px]"
            }`}
          >
            <span className="h-10 max-h-full w-1 rounded-full bg-line/80 opacity-0 transition-[opacity,background-color] group-hover:bg-shell group-hover:opacity-100" />
          </div>
        ))}
        {open && (
          <div
            role="separator"
            aria-orientation="horizontal"
            aria-label="대화 높이 조절"
            title="드래그하여 높이 조절 · 더블클릭하면 기본 높이"
            onPointerDown={startResize}
            onPointerMove={resize}
            onPointerUp={endResize}
            onPointerCancel={endResize}
            onDoubleClick={resetHeight}
            className="group absolute inset-x-4 -top-[5px] z-10 grid h-2.5 cursor-ns-resize touch-none place-items-center select-none"
          >
            <span className="h-1 w-10 rounded-full bg-line/80 transition-colors group-hover:bg-shell" />
          </div>
        )}
        {(open || closing) && (
          <div
            ref={panel}
            style={{ height }}
            data-closing={closing}
            inert={closing}
            onAnimationEnd={(e) => {
              if (closing && e.target === e.currentTarget) setClosing(false);
            }}
            className="host-chat-log flex min-h-0 flex-col border-b border-line"
          >
            <header className="flex items-center gap-2 border-b border-line py-1.5 pr-2 pl-4">
              <span className="size-2 shrink-0 rounded-full" style={{ background: profile.color }} />
              <h2 className="min-w-0 truncate font-semibold">
                {hostName} <span className="font-normal text-muted">· {profile.name}</span>
              </h2>
              <RoleBadge role={profile.role_title} color={profile.color} />
              <div className="ml-auto flex shrink-0 items-center gap-1">
              <button
                type="button"
                onClick={() => onPersona(profile.id)}
                title={`${profile.name}의 역할 · SOUL.md · MEMORY.md 편집`}
                className="rounded-md px-2 py-1 text-muted hover:bg-raised hover:text-text"
              >
                역할/메모리
              </button>
                <button
                  type="button"
                  onClick={() => {
                    chat.restart();
                    inputRef.current?.focus();
                  }}
                  disabled={chat.busy || chat.compacting || chat.messages.length === 0}
                  className="rounded-md px-2 py-1 text-muted hover:bg-raised hover:text-text disabled:opacity-40"
                >
                  새 대화
                </button>
                <CompactButton chat={chat} />
                <ModelSwitcher
                  up
                  profile={profile}
                  nodeId={aiNodeId}
                  model={chat.session?.model ?? null}
                  effort={chat.effort}
                  onSwitch={chat.switchModel}
                />
              </div>
            </header>
            <MessageLog
              chat={chat}
              projectId={null}
              nodeId={aiNodeId}
              color={profile.color}
              intro={`${recipient}에게 메시지를 보내 시작하세요.`}
              className="gap-4 px-4 py-3"
              onOpenLink={(url) => onOpenLink(url, entry.id, aiNodeId)}
              onOpenWorker={(worker) => onOpenWorker(worker, entry.id)}
            />
          </div>
        )}
        <div className="flex items-end gap-1.5 p-2">
          <button
            type="button"
            aria-expanded={open}
            aria-label={open ? "대화 접기" : "대화 펼치기"}
            title={open ? "대화 접기 (Esc)" : "대화 펼치기"}
            onClick={() => onToggle(!open)}
            className="grid size-9 shrink-0 place-items-center rounded-lg text-muted hover:bg-raised hover:text-text"
          >
            <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden>
              <path
                d={open ? "M3 5l4 4 4-4" : "M3 9l4-4 4 4"}
                fill="none"
                stroke="currentColor"
                strokeWidth="1.6"
                strokeLinecap="round"
                strokeLinejoin="round"
              />
            </svg>
          </button>
          <Composer
            chat={chat}
            inputRef={inputRef}
            placeholder={`${recipient}에게 메시지`}
            onSend={() => onToggle(true)}
            className="min-w-0 flex-1"
          />
        </div>
      </div>
    </section>
  );
}
