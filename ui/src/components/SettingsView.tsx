import { lazy, Suspense, useEffect, useId, useRef, useState, type ReactNode } from "react";
import type { UsageSummary, AiProfile, Project } from "../types";
import type { Automations } from "../useAutomations";
import type { Browser } from "../useBrowser";
import type { Transfers } from "../useTransfers";
import type { ServerSettingsProps } from "./ServerSettings";
import { Highlight, SearchContext } from "./SettingsParts";
import { UpdateSettings, outdatedCount, type ClusterUpdate } from "./UpdateSettings";

const AutomationsSettings = lazy(() =>
  import("./AutomationsSettings").then((m) => ({ default: m.AutomationsSettings })),
);
const BrowserSettings = lazy(() =>
  import("./BrowserSettings").then((m) => ({ default: m.BrowserSettings })),
);
const CharacterSettings = lazy(() =>
  import("./CharacterSettings").then((m) => ({ default: m.CharacterSettings })),
);
const ComputerUseSettings = lazy(() =>
  import("./ComputerUseSettings").then((m) => ({ default: m.ComputerUseSettings })),
);
const DiscordSettings = lazy(() =>
  import("./DiscordSettings").then((m) => ({ default: m.DiscordSettings })),
);
const GoogleSettings = lazy(() =>
  import("./GoogleSettings").then((m) => ({ default: m.GoogleSettings })),
);
const SlackSettings = lazy(() =>
  import("./SlackSettings").then((m) => ({ default: m.SlackSettings })),
);
const TelegramSettings = lazy(() =>
  import("./TelegramSettings").then((m) => ({ default: m.TelegramSettings })),
);
const GeneralSettings = lazy(() =>
  import("./GeneralSettings").then((m) => ({ default: m.GeneralSettings })),
);
const NotificationSettings = lazy(() =>
  import("./NotificationSettings").then((m) => ({ default: m.NotificationSettings })),
);
const PersonaSettings = lazy(() =>
  import("./PersonaSettings").then((m) => ({ default: m.PersonaSettings })),
);
const ProviderSettings = lazy(() =>
  import("./ProviderSettings").then((m) => ({ default: m.ProviderSettings })),
);
const ServerSettings = lazy(() =>
  import("./ServerSettings").then((m) => ({ default: m.ServerSettings })),
);
const SharedMemorySettings = lazy(() =>
  import("./SharedMemorySettings").then((m) => ({ default: m.SharedMemorySettings })),
);
const TransferSettings = lazy(() =>
  import("./TransferSettings").then((m) => ({ default: m.TransferSettings })),
);
const UsageSettings = lazy(() =>
  import("./UsageSettings").then((m) => ({ default: m.UsageSettings })),
);
const VoiceSettings = lazy(() =>
  import("./VoiceSettings").then((m) => ({ default: m.VoiceSettings })),
);

interface Section {
  id: string;
  label: string;
  hint: string;
  /** Paths of a 16px line icon. */
  icon: string;
  /** What can be found in the section, for the search. */
  terms: readonly string[];
}

const GROUPS = [
  {
    label: "환경설정",
    sections: [
      {
        id: "general",
        label: "일반",
        hint: "이 창의 기본값과 화면을 바꿉니다.",
        icon: "M2.5 5h6M12 5h1.5M2.5 11H4M7.5 11h6M10.25 3.25v3.5M5.75 9.25v3.5",
        terms: ["기본 호스트", "Main Host", "허브 입자 밀도", "모션", "컴팩트 모드", "화면", "macOS 시스템 권한", "전체 디스크 접근 권한", "손쉬운 사용", "화면 기록", "마이크"],
      },
      {
        id: "notifications",
        label: "알림",
        hint: "알림음과 휴대폰으로 보낼 푸시 알림을 정합니다.",
        icon: "M4 11V7a4 4 0 0 1 8 0v4l1.5 1.5h-11zM6.75 14.5h2.5",
        terms: ["알림음", "소리", "볼륨", "미리 듣기", "차임", "벨", "핑", "우주 펄스", "답변 완료", "작업 완료", "워커", "백그라운드", "푸시 알림", "Firebase", "FCM", "서비스 계정", "모바일", "휴대폰"],
      },
      {
        id: "usage",
        label: "통계 및 사용량",
        hint: "AI가 사용한 토큰과 예상 비용입니다.",
        icon: "M3 13V8.5M8 13V3M13 13V6.5",
        terms: ["실시간 CLI 할당량", "남은 비율", "초기화", "토큰", "예상 비용", "모델별", "프로필별", "요청"],
      },
    ],
  },
  {
    label: "서버 & 네트워크",
    sections: [
      {
        id: "servers",
        label: "서버 · 노드",
        hint: "서버를 추가하고 서버마다 메인 AI를 정합니다.",
        icon: "M2.5 3h11v4h-11zM2.5 9h11v4h-11zM5 5h.01M5 11h.01",
        terms: ["Main Host", "메인 호스트로 지정", "태양 AI", "페어링 코드", "서버 추가", "연결 테스트", "API 토큰", "단독 페일오버", "Standalone Failover", "재동기화"],
      },
      {
        id: "transfers",
        label: "파일 전송",
        hint: "서버 사이에 파일을 보내고 기록을 확인합니다.",
        icon: "M2.5 5.5h10M10 3l2.5 2.5L10 8M13.5 10.5h-10M6 8l-2.5 2.5L6 13",
        terms: ["/send", "파일 보내기", "전송 이력"],
      },
      {
        id: "updates",
        label: "업데이트",
        hint: "서버마다 버전을 확인하고 원격으로 업데이트합니다.",
        icon: "M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM8 11V5.5M5.5 8 8 5.5 10.5 8",
        terms: ["버전", "서버 업데이트", "원격 업데이트", "강제 업데이트", "업데이트 확인", "빌드", "git sha"],
      },
    ],
  },
  {
    label: "AI 기능",
    sections: [
      {
        id: "providers",
        label: "AI 프로바이더",
        hint: "서버마다 사용할 AI의 키와 실행 파일을 설정합니다.",
        icon: "M8 2v3M8 11v3M2 8h3M11 8h3M5.5 5.5h5v5h-5z",
        terms: ["Claude", "Codex", "OpenAI", "Antigravity", "OpenCode", "Ollama", "Local LLM", "API 키", "CLI"],
      },
      {
        id: "memory",
        label: "공통 메모리",
        hint: "모든 서버의 모든 AI가 항상 기억할 내용을 적습니다.",
        icon: "M3.5 2.5h9v11l-4.5-3-4.5 3zM6 5.5h4",
        terms: ["전체 메모리", "공유 메모리", "모든 AI", "모든 서버", "장기 기억", "동기화"],
      },
      {
        id: "persona",
        label: "AI 역할 · 메모리",
        hint: "서버마다 태양 AI가 쓰는 서버 메모리와, AI마다 맡은 역할·지침을 적습니다.",
        icon: "M8 7.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5zM3 13.5c.5-2.5 2.5-4 5-4s4.5 1.5 5 4",
        terms: ["SOUL.md", "MEMORY.md", "실행 권한 모드", "자동 승인", "역할 명칭", "페르소나", "장기 기억"],
      },
      {
        id: "voice",
        label: "음성",
        hint: "AI와 말로 대화하는 방법을 정합니다.",
        icon: "M8 10a2 2 0 0 0 2-2V4a2 2 0 1 0-4 0v4a2 2 0 0 0 2 2zM3.5 7.5V8a4.5 4.5 0 0 0 9 0v-.5M8 12.5v2",
        terms: ["Voice", "라이브 통화", "실시간 음성 통화", "Gemini Live", "OpenAI Realtime", "음성 모드", "STT", "TTS", "Whisper", "Piper", "마이크", "눌러서 말하기", "핸즈프리", "VAD", "자동 음성 읽기", "언어", "말하기 속도", "보이스", "Edge TTS", "스피커", "오디오 장치"],
      },
      {
        id: "character",
        label: "캐릭터",
        hint: "미니 창 캐릭터(Live2D·이미지)와 통화 성격·말투를 정합니다.",
        icon: "M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM5.75 6.75h.01M10.25 6.75h.01M5.5 9.75c.7 1 1.55 1.5 2.5 1.5s1.8-.5 2.5-1.5",
        terms: ["캐릭터", "성격", "말투", "페르소나", "라투디", "Live2D", "Cubism", "아바타", "오브", "오버레이", "미니 창", "단축키", "투명도", "표시 영역", "전신", "상반신"],
      },
      {
        id: "computer",
        label: "컴퓨터 사용",
        hint: "AI가 직접 조작할 수 있는 컴퓨터를 고릅니다.",
        icon: "M2 3h12v8H2zM5.5 13.5h5M8 11v2.5",
        terms: ["Computer Use", "kame computer", "마우스", "키보드", "스크린샷"],
      },
      {
        id: "browser",
        label: "브라우저",
        hint: "AI가 사용하는 브라우저의 상태입니다.",
        icon: "M2 3h12v10H2zM2 6h12M4 4.5h.01M6 4.5h.01",
        terms: ["CDP", "Chromium", "kame browser", "콘솔"],
      },
    ],
  },
  {
    label: "연동 & 자동화",
    sections: [
      {
        id: "discord",
        label: "Discord 연동",
        hint: "서버마다 Discord 채널이나 봇을 연결합니다.",
        icon: "M2.5 3h11v8H8l-3 2.5V11H2.5zM6 7h.01M10 7h.01",
        terms: ["Webhook", "봇 토큰", "채널 ID", "음성채팅방", "/join", "/leave"],
      },
      {
        id: "telegram",
        label: "Telegram 연동",
        hint: "서버마다 Telegram 봇을 연결해 대화합니다.",
        icon: "M14 2.5L2 7.5l4 1.5 1.5 4.5 2-2.5 3.5 2.5zM6 9l5-3.5",
        terms: ["텔레그램", "봇 토큰", "채팅 ID", "BotFather"],
      },
      {
        id: "slack",
        label: "Slack 연동",
        hint: "서버마다 Slack 앱을 Socket Mode로 연결해 대화합니다.",
        icon: "M6 2.5v7M10 6.5v7M2.5 6h7M6.5 10h7",
        terms: ["슬랙", "봇 토큰", "앱 토큰", "채널 ID", "Socket Mode"],
      },
      {
        id: "google",
        label: "Google 연동",
        hint: "캘린더·메일·드라이브를 연결해 일정을 관리합니다.",
        icon: "M2.5 3.5h11v10h-11zM2.5 6.5h11M5.5 2v3M10.5 2v3M5.5 10l1.5 1.5L10.5 9",
        terms: ["구글", "캘린더", "Calendar", "Gmail", "메일", "드라이브", "Drive", "일정", "스케줄", "브리핑", "OAuth"],
      },
      {
        id: "automations",
        label: "자동화",
        hint: "AI가 혼자 실행할 작업을 예약합니다.",
        icon: "M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM8 4.5V8l2.5 1.5",
        terms: ["Cron", "Webhook", "예약", "최근 실행", "지금 실행"],
      },
    ],
  },
] as const satisfies readonly { label: string; sections: readonly Section[] }[];

export type SectionId = (typeof GROUPS)[number]["sections"][number]["id"];

const SECTIONS: readonly (Section & { id: SectionId })[] = GROUPS.flatMap((g) => [...g.sections]);

interface Props extends Omit<ServerSettingsProps, "active"> {
  /** Section to start with. */
  initial?: SectionId;
  /** Opens the AI providers of this server. */
  providersOf?: string;
  /** Opens the role and memory of this AI. */
  personaOf?: string;
  profiles: AiProfile[];
  projects: Project[];
  usage?: UsageSummary;
  browser: Browser;
  transfers: Transfers;
  automations: Automations;
  updates: ClusterUpdate;
  onComputerUse: (nodeId: string, enabled: boolean) => Promise<void>;
  onOpenGoogle?: () => void;
  onClose: () => void;
}

/** Fills the whole window. The title bar is the system's own, so the window can still be moved. */
export function SettingsView(props: Props) {
  const { initial = "general", providersOf, personaOf, onClose, ...context } = props;
  const { systems, online } = context;
  const [chosen, setChosen] = useState<SectionId>(
    personaOf ? "persona" : providersOf ? "providers" : initial,
  );
  const [search, setSearch] = useState("");
  const [opener] = useState(() => document.activeElement);
  const root = useRef<HTMLDivElement>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const id = useId();
  const nodes = systems.map((s) => s.node);

  const query = search.trim().toLowerCase();
  /** Why a section matches: undefined when it does not, "" when its name does. */
  const matchOf = (section: Section): string | undefined =>
    section.label.toLowerCase().includes(query)
      ? ""
      : section.terms.find((term) => term.toLowerCase().includes(query));
  const matches = SECTIONS.filter((s) => matchOf(s) !== undefined);
  // Searching shows the first match right away; clearing it leads back.
  const shown = matches.find((s) => s.id === chosen) ?? matches[0] ?? SECTIONS.find((s) => s.id === chosen)!;
  const group = GROUPS.find((g) => g.sections.some((s) => s.id === shown.id))!;

  // Sections stay mounted once visited, so leaving one never drops something half typed.
  const [visited, setVisited] = useState<ReadonlySet<SectionId>>(new Set([shown.id]));
  if (!visited.has(shown.id)) setVisited(new Set(visited).add(shown.id));

  useEffect(() => {
    scroller.current?.scrollTo(0, 0);
  }, [shown.id]);

  // The rest of the window is inert by now; its focus comes back afterwards.
  useEffect(() => {
    root.current?.querySelector<HTMLElement>('[aria-current="page"]')?.focus({ preventScroll: true });
    return () => {
      if (opener instanceof HTMLElement) opener.focus({ preventScroll: true });
    };
  }, [opener]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // Escape also cancels Korean/Japanese input composition.
      if (e.key !== "Escape" || e.defaultPrevented || e.isComposing || e.keyCode === 229) return;
      e.preventDefault();
      if (search) setSearch("");
      else onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [search, onClose]);

  const contents: Record<SectionId, (active: boolean) => ReactNode> = {
    general: () => (
      <GeneralSettings nodes={nodes} online={online} onSetMainHost={context.onSetMainHost} />
    ),
    notifications: (active) => <NotificationSettings online={online} active={active} />,
    usage: (active) => (
      <UsageSettings nodes={nodes} profiles={context.profiles} today={context.usage} online={online} active={active} />
    ),
    servers: (active) => <ServerSettings {...context} active={active} />,
    transfers: () => (
      <TransferSettings nodes={nodes} projects={context.projects} transfers={context.transfers} online={online} />
    ),
    updates: (active) => (
      <UpdateSettings
        updates={context.updates}
        mainHostId={nodes.find((n) => n.is_main_host)?.id}
        online={online}
        active={active}
      />
    ),
    providers: (active) => (
      <ProviderSettings
        nodes={nodes}
        initialId={providersOf}
        online={online}
        active={active}
        onRefresh={context.onRefresh}
        onShowNodes={() => {
          setSearch("");
          setChosen("servers");
        }}
      />
    ),
    memory: (active) => <SharedMemorySettings online={online} active={active} />,
    persona: (active) => (
      <PersonaSettings
        systems={systems}
        initialId={personaOf}
        online={online}
        active={active}
        onRefresh={context.onRefresh}
      />
    ),
    voice: (active) => <VoiceSettings nodes={nodes} online={online} active={active} />,
    character: (active) => <CharacterSettings online={online} active={active} />,
    computer: (active) => (
      <ComputerUseSettings
        nodes={nodes}
        profiles={context.profiles}
        online={online}
        active={active}
        onComputerUse={context.onComputerUse}
      />
    ),
    browser: () => <BrowserSettings browser={context.browser} online={online} />,
    discord: (active) => <DiscordSettings nodes={nodes} online={online} active={active} />,
    telegram: (active) => <TelegramSettings nodes={nodes} online={online} active={active} />,
    slack: (active) => <SlackSettings nodes={nodes} online={online} active={active} />,
    google: (active) => <GoogleSettings online={online} active={active} onOpenGoogle={context.onOpenGoogle} />,
    automations: (active) => (
      <AutomationsSettings
        systems={systems}
        automations={context.automations}
        online={online}
        active={active}
      />
    ),
  };

  return (
    <SearchContext value={query}>
      <div ref={root} role="dialog" aria-label="설정" className="absolute inset-0 z-20 flex bg-panel">
        <nav aria-label="설정 메뉴" className="flex w-[220px] shrink-0 flex-col border-r border-line bg-ink">
          <div className="space-y-2 p-2.5">
            <button
              type="button"
              title="Esc"
              onClick={onClose}
              className="w-full rounded-md px-2 py-1.5 text-left text-muted hover:bg-raised hover:text-text"
            >
              ← 앱으로 돌아가기
            </button>
            <div className="relative">
              <svg
                viewBox="0 0 16 16"
                aria-hidden
                className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.5"
                strokeLinecap="round"
              >
                <path d="M7 11.5a4.5 4.5 0 1 0 0-9 4.5 4.5 0 0 0 0 9zM10.5 10.5 14 14" />
              </svg>
              <input
                type="search"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder="설정 검색"
                aria-label="설정 검색"
                className="w-full rounded-md border border-line bg-panel py-1 pr-2 pl-8 placeholder:text-muted"
              />
            </div>
          </div>
          <div className="min-h-0 flex-1 space-y-4 overflow-y-auto px-2.5 pt-1 pb-4">
            {GROUPS.map((g) => {
              const items: readonly (Section & { id: SectionId })[] = g.sections;
              const listed = items.filter((s) => matches.includes(SECTIONS.find((m) => m.id === s.id)!));
              if (listed.length === 0) return null;
              return (
                <div key={g.label}>
                  <h2 className="mb-1 px-2 text-[11px] text-muted">{g.label}</h2>
                  <ul className="space-y-0.5">
                    {listed.map((s) => {
                      const term = query && matchOf(s);
                      return (
                        <li key={s.id}>
                          <button
                            type="button"
                            aria-current={s.id === shown.id ? "page" : undefined}
                            onClick={() => setChosen(s.id)}
                            className="flex w-full items-center gap-2.5 rounded-md px-2 py-1.5 text-left text-muted hover:bg-raised hover:text-text aria-[current=page]:bg-line aria-[current=page]:text-text"
                          >
                            <svg
                              viewBox="0 0 16 16"
                              aria-hidden
                              className="size-4 shrink-0"
                              fill="none"
                              stroke="currentColor"
                              strokeWidth="1.3"
                              strokeLinecap="round"
                              strokeLinejoin="round"
                            >
                              <path d={s.icon} />
                            </svg>
                            <span className="min-w-0">
                              <span className="block truncate">
                                <Highlight text={s.label} />
                              </span>
                              {term && (
                                <span className="block truncate text-[11px] leading-4">
                                  <Highlight text={term} />
                                </span>
                              )}
                            </span>
                            {s.id === "updates" && outdatedCount(context.updates.status) > 0 && (
                              <span
                                role="img"
                                aria-label="업데이트 있음"
                                title="업데이트 있음"
                                className="ml-auto size-1.5 shrink-0 rounded-full bg-emerald-400"
                              />
                            )}
                          </button>
                        </li>
                      );
                    })}
                  </ul>
                </div>
              );
            })}
            {matches.length === 0 && <p className="px-2 text-muted">일치하는 설정이 없습니다.</p>}
          </div>
        </nav>
        <main className="flex min-w-0 flex-1 flex-col">
          <p className="shrink-0 border-b border-line px-8 py-2.5 text-xs text-muted">
            설정 <span aria-hidden>›</span> {group.label} <span aria-hidden>›</span>{" "}
            <span className="text-text">{shown.label}</span>
          </p>
          {/* The padding is inside, so a sticky footer reaches the bottom edge. */}
          <div ref={scroller} className="min-h-0 flex-1 overflow-y-auto">
            {SECTIONS.filter((s) => visited.has(s.id)).map((s) => (
              <section
                key={s.id}
                aria-labelledby={`${id}-${s.id}`}
                hidden={s.id !== shown.id}
                className="mx-auto max-w-3xl px-8 pt-7 pb-10"
              >
                <h1 id={`${id}-${s.id}`} className="text-xl font-semibold">
                  <Highlight text={s.label} />
                </h1>
                <p className="mt-1 mb-6 text-muted">{s.hint}</p>
                <div className="space-y-7">
                  <Suspense fallback={<p className="text-sm text-muted">불러오는 중…</p>}>
                    {contents[s.id](s.id === shown.id)}
                  </Suspense>
                </div>
              </section>
            ))}
          </div>
        </main>
      </div>
    </SearchContext>
  );
}
