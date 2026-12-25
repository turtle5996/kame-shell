import {
  memo,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type MouseEvent,
  type SyntheticEvent,
} from "react";
import { api, type Link } from "../api";
import { type System } from "../systems";
import { OS_NAMES, hasGui, type AiProfile, type Node, type Project } from "../types";
import type { ActiveKeys } from "../useActivity";
import { useVoiceContext } from "../useVoice";
import { Badge } from "./Badge";
import { ContextMenu, type ContextMenuItem } from "./ContextMenu";
import { useHostChatHeight } from "./HostChat";
import {
  FolderPlusIcon,
  GlobeIcon,
  PencilIcon,
  PowerIcon,
  RefreshIcon,
  SettingsIcon,
  SparklesIcon,
  TerminalIcon,
} from "./Icons";
import { DENSITY, useMotion, usePreferences } from "../preferences";
import type { UpdateResult } from "./UpdateSettings";
import { createGalaxy, type Galaxy, type View } from "./galaxy";
import {
  PLANET_LABEL,
  SERVER_LABEL,
  SUN_LABEL,
  arrangeServers,
  arrangeSystem,
  place,
  type Body,
  type Size,
} from "./orbits";

/** Height of the collapsed chat bar, which both levels keep clear of. */
const DOCK = 76;
/** Height above a server's AIs that its name and projects take. */
const BAR = 64;
/** Below this the labels are unreadable, so a very tall chat covers the hub instead. */
const MIN_SHRINK = 0.25;
const ZOOM_MS = 480;
/** How long the result of a menu choice stays; a failure waits to be closed. */
const NOTE_MS = 5000;

/** Holds the centre until the server has answered. */
const NOWHERE: System = {
  node: {
    id: "",
    name: "—",
    os: "macos",
    is_main_host: true,
    mode: "offline",
    accent_color: "#64748b",
    has_gui: false,
  },
  sun: null,
  planets: [],
};

const ICON = 14;

const UpdateIcon = () => (
  <svg width={ICON} height={ICON} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={(1.5 * 24) / ICON} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
    <path d="M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 16.5v-9M8 11.5l4-4 4 4" />
  </svg>
);

const ChatIcon = () => (
  <svg width={ICON} height={ICON} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={(1.5 * 24) / ICON} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
    <path d="M20 12a7.5 7.5 0 0 1-11 6.6L4 20l1.4-4.6A7.5 7.5 0 1 1 20 12z" />
  </svg>
);

interface ServerMenu {
  node: Node;
  /** Whether this window is connected to kame-core. */
  online: boolean;
  onVisit: () => void;
  onTerminal: () => void;
  onAddProject: () => void;
  onPing: () => void;
  onSetMainHost: () => void;
  onUpdate?: () => void;
  onServers: () => void;
}

/** What can be done with a server in the galaxy. */
export function serverMenuItems(menu: ServerMenu): ContextMenuItem[] {
  const { node, online } = menu;
  const offline = !online || node.mode === "offline";
  return [
    { label: "서버 열기 (AI 보기)", icon: <GlobeIcon size={ICON} />, onClick: menu.onVisit },
    { label: "터미널 열기", icon: <TerminalIcon size={ICON} />, disabled: offline, onClick: menu.onTerminal },
    { label: "새 프로젝트 추가", icon: <FolderPlusIcon size={ICON} />, onClick: menu.onAddProject },
    // Also for a server that seems offline: this is how to find out.
    { label: "연결 테스트 · 동기화", icon: <RefreshIcon size={ICON} />, disabled: !online, onClick: menu.onPing },
    ...(node.is_main_host
      ? []
      : [
          {
            label: "메인 호스트로 지정",
            icon: <SparklesIcon size={ICON} />,
            disabled: offline,
            onClick: menu.onSetMainHost,
          },
        ]),
    ...(menu.onUpdate
      ? [{ label: "서버 업데이트", icon: <UpdateIcon />, disabled: offline, onClick: menu.onUpdate }]
      : []),
    { type: "separator" },
    { label: "서버 설정 열기", icon: <SettingsIcon size={ICON} />, onClick: menu.onServers },
  ];
}

interface AiMenu {
  /** The main AI of its server. */
  primary: boolean;
  /** Whether a chat with it can be opened now. */
  reachable: boolean;
  online: boolean;
  onChat: () => void;
  onPromote: () => void;
  onPersona: () => void;
}

/** What can be done with an AI of the server that is showing. */
export function aiMenuItems(menu: AiMenu): ContextMenuItem[] {
  return [
    { label: "대화 열기", icon: <ChatIcon />, disabled: !menu.reachable, onClick: menu.onChat },
    ...(menu.primary
      ? []
      : [
          {
            label: "태양 AI로 지정",
            icon: <SparklesIcon size={ICON} />,
            disabled: !menu.online,
            onClick: menu.onPromote,
          },
        ]),
    { label: "역할 · 메모리 편집", icon: <PencilIcon size={ICON} />, onClick: menu.onPersona },
  ];
}

interface SpaceMenu {
  online: boolean;
  onServers: () => void;
  onMeshSync: () => void;
  onAddProject: () => void;
}

/** What is offered where there is neither a server nor an AI. */
export function spaceMenuItems(menu: SpaceMenu): ContextMenuItem[] {
  return [
    { label: "서버 추가 · 페어링", icon: <GlobeIcon size={ICON} />, onClick: menu.onServers },
    {
      label: "전체 서버 상호 동기화",
      icon: <RefreshIcon size={ICON} />,
      disabled: !menu.online,
      onClick: menu.onMeshSync,
    },
    { label: "새 프로젝트 추가", icon: <FolderPlusIcon size={ICON} />, onClick: menu.onAddProject },
  ];
}

export type Hit = { kind: "server" | "ai"; id: string } | { kind: "control" } | null;

/**
 * What of the hub is at the target of a pointer event; null for empty space.
 * The canvas only draws: every server and AI has a button on top that follows it.
 */
export function hitTest(target: EventTarget | null): Hit {
  const element = target as Partial<Element> | null;
  const orb = element?.closest?.<HTMLElement>(".orb");
  if (orb?.dataset.server) return { kind: "server", id: orb.dataset.server };
  if (orb?.dataset.ai) return { kind: "ai", id: orb.dataset.ai };
  return orb || element?.closest?.("button, .hub-tool, .hub-note") ? { kind: "control" } : null;
}

interface Note {
  ok: boolean;
  message: string;
}

interface Props {
  /** The Main Host's first. */
  systems: System[];
  projects: Project[];
  link: Link;
  error?: string;
  activity: ActiveKeys;
  /** Server whose AIs are showing, or null for the galaxy of servers. */
  serverId: string | null;
  /** AI being zoomed into, or null while the hub is showing. */
  focusId: string | null;
  /** The chat covers the lower part; the hub shrinks to stay visible. */
  chatOpen: boolean;
  /** Something covers the whole window, so drawing would be wasted. */
  covered: boolean;
  onVisit: (serverId: string | null) => void;
  onOpen: (profileId: string) => void;
  onChat: () => void;
  /** Opens the AI provider settings of a server. */
  onAddAi: (nodeId: string) => void;
  onProject: (project: Project) => void;
  /** Without a server, the default one is chosen at first. */
  onAddProject: (nodeId?: string) => void;
  /** Opens a shell in the home folder of a server. */
  onTerminal: (nodeId: string) => void;
  onCloseChat: () => void;
  /** Opens the server settings. */
  onServers: () => void;
  /** Opens the role and memory of an AI in the settings. */
  onPersona: (profileId: string) => void;
  onSetMainHost: (nodeId: string) => Promise<void>;
  onPrimaryAi: (nodeId: string, profileId: string) => Promise<void>;
  /** Updates a server, unless an AI is working on it. */
  onUpdateNode: (nodeId: string) => Promise<UpdateResult>;
  /** Opens the update section of the settings. */
  onOpenUpdateSettings: () => void;
  /** Reloads servers and AIs. */
  onRefresh: () => Promise<void>;
}

export const Hub = memo(function Hub(props: Props) {
  const { link, error, activity, serverId, focusId, chatOpen, covered } = props;
  const { density } = usePreferences();
  const motion = useMotion();
  const { onVisit, onOpen, onChat, onAddAi, onProject, onAddProject, onTerminal } = props;
  const { onCloseChat, onServers, onPersona, onSetMainHost, onPrimaryAi, onRefresh } = props;
  const { onUpdateNode, onOpenUpdateSettings } = props;
  const systems = useMemo(
    () => (props.systems.length > 0 ? props.systems : [NOWHERE]),
    [props.systems],
  );
  const online = link === "online";
  const chatHeight = useHostChatHeight();
  const [preview, setPreview] = useState(false);

  // The last server is kept, so zooming out retraces the way in.
  const [lastServer, setLastServer] = useState(serverId);
  if (serverId !== null && serverId !== lastServer) setLastServer(serverId);
  const visited = systems.find((s) => s.node.id === (serverId ?? lastServer));

  const ownProjects = useMemo(
    () => props.projects.filter((p) => p.node_id === visited?.node.id),
    [props.projects, visited?.node.id],
  );

  const root = useRef<HTMLElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const galaxyLayer = useRef<HTMLDivElement>(null);
  const systemLayer = useRef<HTMLDivElement>(null);
  const back = useRef<HTMLButtonElement>(null);
  const projectBar = useRef<HTMLDivElement>(null);
  const galaxy = useRef<Galaxy>(null);
  /** The renderer moves these directly; React never re-renders for an orbit. */
  const planetButtons = useRef(new Map<string, HTMLButtonElement>());
  const [size, setSize] = useState<Size>({ width: 0, height: 0 });
  const measured = size.width > 0;

  const servers = useMemo(
    () =>
      arrangeServers(
        systems.map(({ node }) => ({
          id: node.id,
          color: node.accent_color,
          offline: !online || node.mode === "offline",
        })),
        { width: size.width, height: size.height - DOCK },
      ),
    [systems, online, size],
  );
  const system = useMemo(() => {
    if (!visited) return null;
    const { node, sun, planets } = visited;
    const offline = !online || node.mode === "offline";
    const arranged = arrangeSystem(
      { id: sun?.id ?? node.id, color: sun?.color ?? node.accent_color, offline },
      planets.map(({ id, color }) => ({ id, color, offline })),
      { width: size.width, height: size.height - DOCK - BAR },
    );
    // Every orbit follows the main AI.
    return { ...arranged, sun: { ...arranged.sun, y: arranged.sun.y + BAR } };
  }, [visited, online, size]);

  // Voice belongs to the conversation that was showing when it began, even if
  // the user looks elsewhere before it ends.
  const { phase, speaking } = useVoiceContext();
  const voicing = phase !== "idle" || speaking;
  const [voiceAt, setVoiceAt] = useState<{ server?: string; ai?: string } | null>(null);
  if (voicing !== (voiceAt !== null)) {
    const server = systems.find((s) => s.node.id === serverId) ?? systems[0];
    setVoiceAt(voicing ? { server: server?.node.id, ai: focusId ?? server?.sun?.id } : null);
  }

  /** Servers and AIs at work, for others or for themselves. */
  const busy = useMemo(() => {
    const working = new Set<string>();
    for (const { node, sun, planets } of systems) {
      const ais = sun ? [sun, ...planets] : [];
      const busyAis = ais.filter((p) => activity.has(`ai:${p.id}`) || p.id === voiceAt?.ai);
      const machine = activity.has(`node:${node.id}`) || activity.has(`chat:${node.id}`);
      for (const p of busyAis) working.add(p.id);
      const heard = voiceAt !== null && !voiceAt.ai && voiceAt.server === node.id;
      if (machine || heard || busyAis.length > 0) working.add(node.id);
      // Events that name only the machine light up its main AI.
      if (machine && sun) working.add(sun.id);
    }
    return working;
  }, [systems, activity, voiceAt]);

  useLayoutEffect(() => {
    const el = root.current!;
    // Layout size: unlike getBoundingClientRect it ignores the zoom transform.
    const measure = () =>
      setSize((old) =>
        old.width === el.clientWidth && old.height === el.clientHeight
          ? old
          : { width: el.clientWidth, height: el.clientHeight },
      );
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  useLayoutEffect(() => {
    const show = (layer: HTMLDivElement | null, { x, y, scale, opacity }: View) => {
      if (!layer) return;
      layer.style.transform = `translate(${x}px, ${y}px) scale(${scale})`;
      layer.style.opacity = String(opacity);
    };
    const engine = createGalaxy(canvas.current!, {
      onPlace: (id, x, y) => {
        const button = planetButtons.current.get(id);
        if (button) button.style.transform = `translate(${x}px, ${y}px)`;
      },
      onCamera: (near, far) => {
        show(galaxyLayer.current, near);
        show(systemLayer.current, far);
      },
    });
    galaxy.current = engine;
    return () => {
      engine.destroy();
      galaxy.current = null;
    };
  }, []);

  useLayoutEffect(() => {
    if (measured) {
      galaxy.current?.setScene({ ...size, servers, serverId: visited?.node.id ?? null, system });
    }
  }, [measured, size, servers, visited, system]);

  useLayoutEffect(() => galaxy.current?.setZoomed(serverId !== null), [serverId]);

  useEffect(() => {
    const everyone = () =>
      new Set(
        systems.flatMap(({ node, sun, planets }) => [
          node.id,
          ...(sun ? [sun.id] : []),
          ...planets.map((p) => p.id),
        ]),
      );
    galaxy.current?.setActive(preview ? everyone() : busy);
  }, [preview, systems, busy]);

  // Keep drawing until the zoom has finished, then cost nothing.
  useLayoutEffect(() => {
    galaxy.current?.setFrozen(focusId !== null);
    if (covered) {
      galaxy.current?.setPaused(true);
      return;
    }
    if (focusId === null) {
      galaxy.current?.setPaused(false);
      return;
    }
    const timer = setTimeout(() => galaxy.current?.setPaused(true), ZOOM_MS);
    return () => clearTimeout(timer);
  }, [focusId, covered]);

  useLayoutEffect(() => {
    galaxy.current?.setLook({ density: DENSITY[density], motion });
  }, [density, motion]);

  // The clicked button goes away with its level; pass its keyboard focus on.
  const before = useRef(serverId);
  useEffect(() => {
    const left = before.current;
    before.current = serverId;
    const focused = document.activeElement;
    const ours =
      focused === document.body ||
      focused === back.current ||
      projectBar.current?.contains(focused) ||
      root.current!.contains(focused);
    if (left === serverId || !ours) return;
    if (serverId !== null) back.current?.focus({ preventScroll: true });
    else {
      galaxyLayer.current
        ?.querySelector<HTMLElement>(`[data-server="${CSS.escape(left!)}"]`)
        ?.focus({ preventScroll: true });
    }
  }, [serverId]);

  // AIs stand still while a workspace is open, so the clock at the start says
  // where the target is. It is kept for the way back.
  const [seen, setSeen] = useState(focusId);
  const [target, setTarget] = useState<{ id: string; clock: number } | null>(null);
  if (focusId !== seen) {
    setSeen(focusId);
    if (focusId !== null) setTarget({ id: focusId, clock: galaxy.current?.clock() ?? 0 });
  }
  const origin = useMemo(() => {
    const planet = system?.planets.find((p) => p.id === target?.id);
    if (planet) return place(system!, planet, target!.clock);
    return system?.sun ?? { x: size.width / 2, y: size.height / 2 };
  }, [system, target, size]);

  const top = serverId !== null ? BAR : 0;
  const shrink = chatOpen
    ? Math.max(MIN_SHRINK, 1 - chatHeight / Math.max(1, size.height - DOCK - top))
    : 1;
  // One fixed origin and the same function list in every state, so the three interpolate.
  const stage: CSSProperties = {
    transformOrigin: "0 0",
    transform:
      focusId !== null
        ? `translate(${size.width / 2 - origin.x * 4}px, ${size.height / 2 - origin.y * 4}px) scale(4)`
        : `translate(${(size.width * (1 - shrink)) / 2}px, ${top * (1 - shrink)}px) scale(${shrink})`,
  };
  // An AI under the pointer waits to be clicked.
  const hold = (e: SyntheticEvent) =>
    galaxy.current?.setHeld((e.target as Element).closest(".orb-planet") !== null);
  const release = () => galaxy.current?.setHeld(false);

  // The dock can only reach a main AI whose server is up.
  const mainAiReachable = Boolean(visited?.sun && (visited.node.is_main_host || !system?.sun.offline));
  const openMainAi = () => {
    if (mainAiReachable) onChat();
  };

  const [menu, setMenu] = useState<{ x: number; y: number; label: string; items: ContextMenuItem[] }>();
  const [note, setNote] = useState<Note>();
  useEffect(() => {
    if (!note?.ok) return;
    const timer = setTimeout(() => setNote(undefined), NOTE_MS);
    return () => clearTimeout(timer);
  }, [note]);

  /** Does what a menu offered and tells what came of it. */
  const run = async (job: () => Promise<Note>) => {
    setNote(undefined);
    try {
      setNote(await job());
    } catch (e) {
      setNote({ ok: false, message: e instanceof Error ? e.message : String(e) });
    }
  };
  // A successful ping also syncs the AIs of the remote server.
  const ping = (node: Node) =>
    run(async () => {
      const { ok, message, latency_ms } = await api.pingNode(node.id);
      // Answered by now, so a failed refresh must not look like a failed test.
      await onRefresh().catch(() => undefined);
      return { ok, message: `${node.name}: ${ok ? `연결됨 · ${latency_ms}ms` : `연결 실패 · ${message}`}` };
    });
  const [waking, setWaking] = useState(false);
  const wake = async (node: Node) => {
    setWaking(true);
    await run(async () => {
      const { ok, message } = await api.wakeNode(node.id);
      return { ok, message: `${node.name}: ${message}` };
    });
    setWaking(false);
  };
  const setMainHost = (node: Node) =>
    run(async () => {
      await onSetMainHost(node.id);
      return { ok: true, message: `${node.name}: 메인 호스트로 지정했습니다.` };
    });
  const update = (node: Node) =>
    run(async () => {
      const { ok, message, busy } = await onUpdateNode(node.id);
      // The settings tell what it is waiting for, and can force it.
      if (busy) onOpenUpdateSettings();
      return { ok, message: `${node.name}: ${message}` };
    });
  const promote = (node: Node, profile: AiProfile) =>
    run(async () => {
      await onPrimaryAi(node.id, profile.id);
      return { ok: true, message: `${node.name}의 태양 AI: ${profile.name}` };
    });
  const meshSync = () =>
    run(async () => {
      const { total_peers, synced_nodes, failed_nodes } = await api.meshBroadcast();
      await onRefresh().catch(() => undefined);
      if (total_peers === 0) return { ok: true, message: "동기화할 다른 서버가 없습니다." };
      const nameOf = (id: string) => systems.find((s) => s.node.id === id)?.node.name ?? id;
      return {
        ok: failed_nodes.length === 0,
        message: [
          ...(synced_nodes.length > 0 ? [`${synced_nodes.length}개 서버 상호 동기화 완료`] : []),
          ...failed_nodes.map((f) => `${nameOf(f.node_id)}: ${f.error}`),
        ].join("\n"),
      };
    });

  const menuAt = (hit: Hit): { label: string; items: ContextMenuItem[] } | null => {
    if (hit?.kind === "control") return null;
    if (hit?.kind === "server") {
      const node = systems.find((s) => s.node.id === hit.id)?.node;
      if (!node) return null;
      return {
        label: `${node.name} 메뉴`,
        items: serverMenuItems({
          node,
          online,
          onVisit: () => onVisit(node.id),
          onTerminal: () => onTerminal(node.id),
          onAddProject: () => onAddProject(node.id),
          onPing: () => void ping(node),
          onSetMainHost: () => void setMainHost(node),
          onUpdate: () => void update(node),
          onServers,
        }),
      };
    }
    if (hit?.kind === "ai") {
      if (!visited) return null;
      const { node, sun, planets } = visited;
      const primary = sun?.id === hit.id;
      const profile = primary ? sun : planets.find((p) => p.id === hit.id);
      if (!profile) return null;
      return {
        label: `${profile.name} 메뉴`,
        items: aiMenuItems({
          primary,
          reachable: primary ? mainAiReachable : online && node.mode !== "offline",
          online,
          onChat: primary ? openMainAi : () => onOpen(profile.id),
          onPromote: () => void promote(node, profile),
          onPersona: () => onPersona(profile.id),
        }),
      };
    }
    return {
      label: "허브 메뉴",
      items: spaceMenuItems({
        online,
        onServers,
        onMeshSync: () => void meshSync(),
        onAddProject: () => onAddProject(serverId ?? undefined),
      }),
    };
  };
  const openMenu = (e: MouseEvent) => {
    const next = menuAt(hitTest(e.target));
    if (!next) return;
    e.preventDefault();
    setMenu({ x: e.clientX, y: e.clientY, ...next });
  };

  // A press outside of a menu closes it, and should do nothing else. Listens
  // from the start, so it is asked before the menu that is about to close.
  const closedMenu = useRef(false);
  useEffect(() => {
    const onPointerDown = () => {
      closedMenu.current = document.querySelector('[role="menu"]') !== null;
    };
    window.addEventListener("pointerdown", onPointerDown, true);
    return () => window.removeEventListener("pointerdown", onPointerDown, true);
  }, []);
  const clickSpace = (e: MouseEvent) => {
    if (chatOpen && !menu && !closedMenu.current && hitTest(e.target) === null) onCloseChat();
  };

  return (
    <div className="absolute inset-0 overflow-hidden" onContextMenu={openMenu} onClick={clickSpace}>
      {/* Outside the stage, so it fills the view at every zoom level. */}
      <div className="cosmos" data-hidden={focusId !== null} aria-hidden />
      <section
        ref={root}
        className="layer"
        data-hidden={focusId !== null}
        style={stage}
        aria-label={serverId !== null && visited ? `${visited.node.name}의 AI` : "서버"}
        onPointerOver={hold}
        onPointerLeave={release}
        onFocus={hold}
        onBlur={release}
      >
        <canvas ref={canvas} className="absolute inset-0 size-full" aria-hidden />

        <div ref={galaxyLayer} className="hub-level" inert={serverId !== null}>
          {measured &&
            systems.map(({ node }, i) => (
              <ServerOrb
                key={node.id}
                node={node}
                body={servers[i]!}
                main={i === 0}
                status={nodeStatus(node, link, busy.has(node.id))}
                onClick={() => onVisit(node.id)}
              />
            ))}
        </div>

        <div ref={systemLayer} className="hub-level" inert={serverId === null}>
          {measured && visited && system && (
            <>
              <button
                type="button"
                className="orb"
                style={orbStyle(system.sun)}
                data-ai={visited.sun?.id}
                data-offline={system.sun.offline}
                // Really disabled, it would not get right clicks either.
                aria-disabled={!mainAiReachable}
                title={visited.sun ? `${visited.sun.name}와 대화` : undefined}
                onClick={openMainAi}
              >
                <span className="orb-label" style={{ width: SUN_LABEL.width }}>
                  {visited.sun ? (
                    <AiText profile={visited.sun} main working={busy.has(visited.sun.id)} />
                  ) : (
                    <span className="max-w-full truncate text-sm font-semibold">
                      {visited.node.name}
                    </span>
                  )}
                </span>
              </button>
              {!visited.sun && visited.node.id && (
                <button
                  type="button"
                  onClick={() => onAddAi(visited.node.id)}
                  className="pointer-events-auto absolute -translate-x-1/2 rounded px-2 py-1 text-xs whitespace-nowrap text-muted hover:text-text"
                  style={{ left: system.sun.x, top: system.sun.y + system.sun.r * 1.34 + 26 }}
                >
                  연결된 AI 없음 — 설정에서 추가
                </button>
              )}
              {visited.planets.map((profile, i) => {
                const body = system.planets[i]!;
                return (
                  <button
                    key={profile.id}
                    ref={(el) => {
                      if (el) planetButtons.current.set(profile.id, el);
                      else planetButtons.current.delete(profile.id);
                    }}
                    type="button"
                    className="orb orb-planet"
                    style={orbStyle(body)}
                    data-ai={profile.id}
                    data-offline={body.offline}
                    aria-disabled={body.offline}
                    title={`${profile.name} 작업 공간 열기`}
                    onClick={() => {
                      if (!body.offline) onOpen(profile.id);
                    }}
                  >
                    <span className="orb-label" style={{ width: PLANET_LABEL.width }}>
                      <AiText profile={profile} working={busy.has(profile.id)} />
                    </span>
                  </button>
                );
              })}
            </>
          )}
        </div>
      </section>

      <div
        className="hub-tool absolute top-3 left-3 flex max-w-[60%] items-center gap-3 text-xs"
        data-hidden={serverId === null || focusId !== null}
      >
        <button
          ref={back}
          type="button"
          title="Esc"
          onClick={() => onVisit(null)}
          className="shrink-0 rounded-full border border-line bg-panel/80 px-3 py-1 hover:bg-raised"
        >
          ← 전체 서버
        </button>
        {visited && (
          <span className="flex min-w-0 items-center gap-2 text-muted">
            <span className="truncate font-semibold text-text">{visited.node.name}</span>
            <Status text={nodeStatus(visited.node, link, busy.has(visited.node.id))} node={visited.node} />
          </span>
        )}
        {visited?.node.id && (
          <button
            type="button"
            disabled={!online || visited.node.mode === "offline"}
            title={
              online && visited.node.mode !== "offline"
                ? `${visited.node.name}의 터미널 열기`
                : "서버가 오프라인입니다"
            }
            onClick={() => onTerminal(visited.node.id)}
            className="flex shrink-0 items-center gap-1.5 rounded-full border border-line bg-panel/80 px-3 py-1 hover:border-shell/60 hover:bg-raised disabled:pointer-events-none disabled:opacity-40"
          >
            <TerminalIcon size={13} /> 터미널
          </button>
        )}
        {visited?.node.wol_enabled && visited.node.wol_mac && (
          <button
            type="button"
            disabled={!online || visited.node.mode !== "offline" || waking}
            title={
              !online
                ? "Main Host에 연결되어 있지 않습니다"
                : visited.node.mode !== "offline"
                  ? "서버가 이미 온라인입니다"
                  : `Wake-on-LAN으로 ${visited.node.name}의 전원 켜기`
            }
            onClick={() => void wake(visited.node)}
            className="flex shrink-0 items-center gap-1.5 rounded-full border border-line bg-panel/80 px-3 py-1 enabled:hover:border-shell/60 enabled:hover:bg-raised disabled:opacity-40"
          >
            <PowerIcon size={13} /> {waking ? "켜는 중…" : "전원 켜기"}
          </button>
        )}
      </div>
      {visited?.node.id && (
        <div
          ref={projectBar}
          role="group"
          aria-label="이 서버의 프로젝트"
          className="hub-tool absolute inset-x-3 top-12 flex items-center gap-1.5 text-xs"
          data-hidden={serverId === null || focusId !== null}
        >
          <span className="mr-1 shrink-0 text-[11px] text-muted">이 서버의 프로젝트</span>
          {ownProjects.length > 0 && (
            <div className="project-pills flex min-w-0 gap-1.5 overflow-x-auto">
              {ownProjects.map((project) => (
                <button
                  key={project.id}
                  type="button"
                  title={project.root_path}
                  onClick={() => onProject(project)}
                  className="max-w-44 shrink-0 truncate rounded-full border border-line bg-panel/80 px-3 py-0.5 hover:border-shell/60 hover:bg-raised"
                >
                  {project.name}
                </button>
              ))}
            </div>
          )}
          <button
            type="button"
            onClick={() => onAddProject(visited.node.id)}
            className="shrink-0 rounded-full border border-dashed border-line bg-panel/80 px-3 py-0.5 text-muted hover:border-shell/60 hover:text-text"
          >
            + 프로젝트
          </button>
        </div>
      )}
      <button
        type="button"
        aria-pressed={preview}
        onClick={() => setPreview((v) => !v)}
        className="hub-tool absolute top-3 right-3 rounded-full border border-line bg-panel/80 px-3 py-1 text-xs text-muted hover:text-text aria-pressed:border-shell aria-pressed:text-shell"
        data-hidden={focusId !== null}
      >
        통신 모션 미리보기
      </button>
      {focusId === null && (error || note) && (
        <div
          className={`pointer-events-none absolute inset-x-0 flex flex-col items-center gap-2 px-8 ${serverId === null ? "top-12" : "top-20"}`}
        >
          {error && (
            <p role="alert" className="hub-note selectable pointer-events-auto text-center text-danger">
              {error}
            </p>
          )}
          {note && (
            <div
              role={note.ok ? "status" : "alert"}
              className={`hub-note pointer-events-auto flex max-w-lg items-start gap-2 rounded-lg border bg-panel/95 px-3 py-1.5 text-xs ${
                note.ok ? "border-shell/40 text-shell" : "border-danger/40 text-danger"
              }`}
            >
              <p className="selectable min-w-0 flex-1 break-words whitespace-pre-wrap">{note.message}</p>
              <button type="button" aria-label="알림 닫기" onClick={() => setNote(undefined)}>
                ✕
              </button>
            </div>
          )}
        </div>
      )}
      {menu && <ContextMenu {...menu} onClose={() => setMenu(undefined)} />}
    </div>
  );
});

/** `left` and `top` of an orbiting AI stay 0; the renderer moves it. */
const orbStyle = (body: { r: number; color: string; x?: number; y?: number }): CSSProperties => ({
  left: body.x ?? 0,
  top: body.y ?? 0,
  width: body.r * 2,
  height: body.r * 2,
  ["--orb" as string]: body.color,
});

const OFFLINE = "오프라인";
const WORKING = "작업 중";

function nodeStatus(node: Node, link: Link, working: boolean): string {
  if (link === "connecting") return "연결 중";
  if (link === "offline" || node.mode === "offline") return OFFLINE;
  if (working) return WORKING;
  return node.mode === "standalone" ? "단독 작동" : "온라인";
}

/** Pulses, unless motion is off: the global 1ms override would make it flicker. */
function WorkingDot({ color }: { color: string }) {
  const motion = useMotion();
  return (
    <span
      className={`size-1.5 shrink-0 rounded-full ${motion ? "animate-pulse" : ""}`}
      style={{ background: color, boxShadow: `0 0 6px ${color}` }}
    />
  );
}

function Status({ text, node }: { text: string; node: Node }) {
  const dim = text === OFFLINE || text === "연결 중";
  return (
    <span className="flex shrink-0 items-center gap-1.5 text-[11px] leading-4 whitespace-nowrap text-muted">
      {text === WORKING ? (
        <WorkingDot color={node.accent_color} />
      ) : (
        <span
          className={`size-1.5 rounded-full ${dim ? "border border-muted" : ""}`}
          style={dim ? undefined : { background: node.accent_color }}
        />
      )}
      {text}
    </span>
  );
}

interface ServerProps {
  node: Node;
  body: Body;
  main: boolean;
  status: string;
  onClick: () => void;
}

function ServerOrb({ node, body, main, status, onClick }: ServerProps) {
  const machine = !hasGui(node)
    ? OS_NAMES[node.os]
    : node.computer_use_enabled
      ? "Computer Use"
      : "GUI";
  return (
    <button
      type="button"
      className="orb"
      style={orbStyle(body)}
      data-server={node.id}
      data-offline={body.offline}
      disabled={!node.id}
      title={`${node.name}의 AI 보기`}
      onClick={onClick}
    >
      {main ? (
        <span className="flex max-w-[78%] flex-col items-center gap-0.5">
          <span className="text-[10px] leading-4 font-semibold tracking-[0.18em] whitespace-nowrap text-muted">
            MAIN HOST
          </span>
          <span className="line-clamp-2 max-w-full text-[17px] leading-5.5 font-semibold break-words">
            {node.name}
          </span>
          <Status text={status} node={node} />
          {node.id && (
            <span className="mt-0.5 rounded-full border border-text/20 px-2 text-[10px] leading-4 whitespace-nowrap text-muted">
              {machine}
            </span>
          )}
        </span>
      ) : (
        <span className="orb-label" style={{ width: SERVER_LABEL.width }}>
          <span className="max-w-full truncate leading-4.5 font-semibold">{node.name}</span>
          <Status text={status} node={node} />
        </span>
      )}
    </button>
  );
}

interface AiTextProps {
  profile: AiProfile;
  main?: boolean;
  working: boolean;
}

function AiText({ profile, main = false, working }: AiTextProps) {
  const role = profile.role_title || (main ? "메인 AI" : "");
  return (
    <>
      <span className={`max-w-full truncate font-semibold ${main ? "text-[17px] leading-6" : "leading-4.5"}`}>
        {profile.name}
      </span>
      <span className="flex max-w-full items-center gap-1.5 text-[11px] leading-4.5 whitespace-nowrap text-muted">
        {role && <span className="min-w-0 truncate">{role}</span>}
        {/* Little fits below a planet: while it works, its status matters more than its backend. */}
        {(main || !working) && (
          <Badge backend={profile.backend_type} color={profile.color} />
        )}
        {working && (
          <span className="flex shrink-0 items-center gap-1.5" style={{ color: profile.color }}>
            <WorkingDot color={profile.color} />
            {WORKING}
          </span>
        )}
      </span>
    </>
  );
}
