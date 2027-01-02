import { DirectCuButtons } from "./DirectCuButtons";
import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import type { Link } from "../api";
import type { ConnectionMode } from "../connection";
import type { Node, ProviderQuota, UsageSummary } from "../types";
import { formatShortcut } from "../overlayProtocol";
import { usePreferences, type QuotaDisplayMode } from "../preferences";
import { QUOTA_MODE_NAMES, quotaColor, quotaDisplayText, quotaDisplayValue, quotaHighlights } from "../quota";
import { loadQuotas, useQuotas } from "../useQuotas";
import { isLiveBackend, LIVE_NAMES } from "../liveAudio";
import type { LiveVoice } from "../useLiveVoice";
import type { Voice } from "../useVoice";
import { LoopPill } from "./Chat";
import { ArchiveIcon, MicIcon, MicOffIcon, PhoneIcon, SettingsIcon, VolumeIcon } from "./Icons";
import { NoteBadge } from "./NoteBadge";
import { ProviderLogo } from "./ProviderLogo";
import { QuotaPopover } from "./QuotaPopover";
import { UnreadFiles } from "./UnreadFiles";

const LINK_TEXT: Record<Link, string> = {
  connecting: "연결 중",
  online: "온라인",
  offline: "오프라인",
};
const LINK_COLOR: Record<Link, string> = {
  connecting: "bg-muted",
  online: "bg-shell",
  offline: "bg-danger",
};

interface HubStatusProps {
  link: Link;
  mainHost?: Node;
  mode: ConnectionMode;
  /** The Main Host on another machine, if there is one. */
  hubName: string | null;
  /** It was lost, and answers again. */
  remoteAvailable: boolean;
  /** Gives false when the Main Host is still out of reach. */
  onReconnect: () => Promise<boolean>;
}

interface Props extends HubStatusProps {
  nodes: Node[];
  usage?: UsageSummary;
  voice: Voice;
  live: LiveVoice;
  /** Opens the voice section of the settings. */
  onVoiceSettings: () => void;
  /** Opens the usage section of the settings. */
  onUsageSettings: () => void;
  /** Opens the AI providers of a server in the settings. */
  onProviderSettings: (nodeId?: string) => void;
  /** Servers that a newer version is available for. */
  outdatedCount: number;
  /** Opens the update section of the settings. */
  onOpenUpdateSettings: () => void;
  /** Opens the voice notes and files of live calls. */
  onOpenLiveFiles?: () => void;
}

export function StatusBar({
  link,
  nodes,
  mainHost,
  mode,
  hubName,
  remoteAvailable,
  onReconnect,
  usage,
  voice,
  live,
  onVoiceSettings,
  onUsageSettings,
  onProviderSettings,
  outdatedCount,
  onOpenUpdateSettings,
  onOpenLiveFiles,
}: Props) {
  return (
    <footer className="flex min-h-10 shrink-0 flex-wrap items-center gap-x-4 gap-y-1.5 border-t border-line bg-panel px-4 py-2 text-xs text-muted">
      <HubStatus
        link={link}
        mainHost={mainHost}
        mode={mode}
        hubName={hubName}
        remoteAvailable={remoteAvailable}
        onReconnect={onReconnect}
      />
      <div className="flex min-w-0 flex-wrap items-center gap-2">
        <VoicePill voice={voice} onSettings={onVoiceSettings} />
        <DirectCuButtons />
        <LiveButton
          live={live}
          backend={voice.settings.live_backend}
          online={link === "online"}
          onSettings={onVoiceSettings}
        />
        {onOpenLiveFiles && (
          <button
            type="button"
            title="라이브 보관함: 음성 메모와 파일"
            onClick={onOpenLiveFiles}
            className="flex shrink-0 items-center gap-1.5 rounded-full border border-line px-2.5 py-0.5 whitespace-nowrap text-text hover:bg-raised"
          >
            <ArchiveIcon size={14} />
            보관함
            <UnreadFiles count={live.unreadFiles} />
          </button>
        )}
        {live.screenSharing && (
          <button
            type="button"
            title="클릭하면 화면 공유를 끕니다"
            onClick={live.stopScreenShare}
            className="flex shrink-0 items-center gap-1.5 rounded-full border border-danger/50 bg-danger/10 px-2.5 py-0.5 whitespace-nowrap text-danger hover:bg-danger/20"
          >
            <span className="size-1.5 animate-pulse rounded-full bg-danger" />
            화면 공유 중 · 끄기
          </button>
        )}
        {live.noteRecording && <NoteBadge target={live.noteTarget} />}
        <UpdatePill count={outdatedCount} onOpen={onOpenUpdateSettings} />
      </div>
      <UsagePill
        nodes={nodes}
        mainHost={mainHost}
        usage={usage}
        online={link === "online"}
        onUsage={onUsageSettings}
        onProviders={onProviderSettings}
      />
    </footer>
  );
}

/** Only there while a server can be updated. */
export function UpdatePill({ count, onOpen }: { count: number; onOpen: () => void }) {
  if (count === 0) return null;
  return (
    <button
      type="button"
      title={`서버 ${count}대에 업데이트가 있습니다 · 클릭하면 업데이트 설정을 엽니다`}
      onClick={onOpen}
      className="shrink-0 rounded-full border border-emerald-400/30 bg-emerald-400/10 px-2.5 py-0.5 whitespace-nowrap text-emerald-300 hover:bg-emerald-400/20"
    >
      {`↑ 업데이트 (${count})`}
    </button>
  );
}

/** Which server this window works with. */
function HubStatus({ link, mainHost, mode, hubName, remoteAvailable, onReconnect }: HubStatusProps) {
  const [working, setWorking] = useState(false);
  const [failed, setFailed] = useState(false);
  const fallback = mode === "standalone_fallback";
  useEffect(() => {
    if (remoteAvailable || !fallback) setFailed(false);
  }, [remoteAvailable, fallback]);

  const reconnect = async () => {
    setWorking(true);
    setFailed(false);
    const back = await onReconnect();
    setWorking(false);
    setFailed(!back);
  };
  const state = link === "online" ? "" : `: ${LINK_TEXT[link]}`;
  const text = fallback
    ? `단독 모드 (${hubName} ${remoteAvailable ? "복구됨" : "오프라인"})${state}`
    : mode === "remote_hub"
      ? `중앙 허브 · ${hubName}${state}`
      : `Main Host${mainHost ? ` ${mainHost.name}` : ""}: ${LINK_TEXT[link]}`;
  return (
    <div className="flex min-w-0 items-center gap-2">
      <span role="status" title={text} className="flex min-w-0 items-center gap-2">
        <span
          className={`size-2 shrink-0 rounded-full ${fallback && link === "online" ? "bg-amber-400" : LINK_COLOR[link]}`}
        />
        <span className="truncate">{text}</span>
      </span>
      {fallback && (
        <button
          type="button"
          disabled={working}
          title={
            failed
              ? `${hubName} 서버에 아직 연결할 수 없습니다`
              : `${hubName} 서버에 다시 연결합니다. 열린 화면은 닫힙니다`
          }
          onClick={() => void reconnect()}
          className={`shrink-0 rounded-full border px-2.5 py-0.5 hover:bg-raised disabled:opacity-40 ${
            remoteAvailable ? "border-shell/50 bg-shell/10 text-shell" : "border-line text-text"
          }`}
        >
          {working ? "연결 중…" : failed ? "연결 실패 · 재시도" : "재연결"}
        </button>
      )}
    </div>
  );
}

interface QuotaSummaryProps {
  providers: readonly ProviderQuota[];
  mode: QuotaDisplayMode;
}

/** The 5h and weekly limits of every live AI; without any, just a name for the button. */
export function QuotaSummary({ providers, mode }: QuotaSummaryProps) {
  const highlights = quotaHighlights(providers);
  if (highlights.length === 0) return <span className="text-muted">사용량</span>;
  return (
    <span className="flex flex-wrap items-center gap-x-2 gap-y-0.5 whitespace-nowrap">
      {highlights.map(({ provider, name, windows }, i) => {
        // The bucket's own label also tells which models of Antigravity are meant.
        const limits = windows.map((w) => `${w.bucket.label} ${quotaDisplayText(w.bucket.remaining_percent, mode)}`);
        const title = `${name} (${QUOTA_MODE_NAMES[mode]}): ${limits.join(" · ")}`;
        return (
          <Fragment key={provider}>
            {i > 0 && <span aria-hidden className="h-3 w-px bg-muted/40" />}
            <span role="img" aria-label={title} title={title} className="flex items-center gap-1">
              <ProviderLogo provider={provider} name={name} size={13} />
              {windows.map(({ window, label, bucket }, j) => (
                <Fragment key={window}>
                  {j > 0 && <span className="text-muted">·</span>}
                  <span className={`font-medium ${quotaColor(bucket.remaining_percent).text}`}>
                    {quotaDisplayValue(bucket.remaining_percent, mode)}%
                  </span>
                  <span className="text-[11px] text-muted">{label}</span>
                </Fragment>
              ))}
            </span>
          </Fragment>
        );
      })}
    </span>
  );
}

interface UsagePillProps {
  nodes: Node[];
  mainHost?: Node;
  usage?: UsageSummary;
  online: boolean;
  onUsage: () => void;
  onProviders: (nodeId?: string) => void;
}

/** The quotas of the Main Host; opens the details of every server. */
function UsagePill({ nodes, mainHost, usage, online, onUsage, onProviders }: UsagePillProps) {
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const close = useCallback(() => setOpen(false), []);
  const hostId = mainHost?.id;
  const { data } = useQuotas(hostId);
  const { quotaDisplayMode } = usePreferences();

  // `usage` changes with every answer of an AI, which is when the quotas change too.
  useEffect(() => {
    if (hostId && online) loadQuotas(hostId, 60_000);
  }, [hostId, online, usage]);

  return (
    <div className="relative ml-auto max-w-full shrink-0">
      <button
        ref={trigger}
        type="button"
        aria-haspopup="dialog"
        aria-expanded={open}
        title="사용량 보기"
        onClick={() => setOpen((o) => !o)}
        className={`rounded-md px-2 py-0.5 text-text tabular-nums hover:bg-raised ${open ? "bg-raised" : ""}`}
      >
        <QuotaSummary providers={data?.providers ?? []} mode={quotaDisplayMode} />
      </button>
      {open && (
        <QuotaPopover
          nodes={nodes}
          initialNodeId={hostId}
          online={online}
          trigger={trigger}
          onClose={close}
          onUsage={onUsage}
          onProviders={onProviders}
        />
      )}
    </div>
  );
}

/** Stops whatever voice is doing right now; otherwise turns the voice mode on or off. */
function VoicePill({ voice, onSettings }: { voice: Voice; onSettings: () => void }) {
  const { phase, speaking, settings } = voice;
  const on = settings.voice_mode !== "off";
  const [Icon, text, title, color, onClick] =
    phase === "listening"
      ? ([MicIcon, "듣는 중…", "클릭하면 듣기를 마칩니다", "border-danger/50 bg-danger/10 text-danger", voice.stopListening] as const)
      : phase === "transcribing"
        ? ([MicIcon, "변환 중…", "클릭하면 취소합니다", "border-shell/50 text-shell", voice.cancelListening] as const)
        : speaking
          ? ([VolumeIcon, "말하는 중", "클릭하면 말하기를 중단합니다", "border-shell/50 bg-shell/10 text-shell", voice.stopSpeaking] as const)
          : on
            ? ([
                MicIcon,
                "음성 대기",
                `${settings.voice_mode === "push_to_talk" ? "Option(Alt)+Space를 누른 채 말하세요" : "마이크 버튼을 누르면 연속 대화를 시작합니다"} · 클릭하면 음성을 끕니다`,
                "border-line text-text",
                voice.toggleMode,
              ] as const)
            : ([MicOffIcon, "음성 꺼짐", "클릭하면 음성을 켭니다", "border-line", voice.toggleMode] as const);
  return (
    <span className="flex shrink-0 items-center gap-1">
      {voice.handsFreeLoop ? (
        <LoopPill onEnd={voice.endLoop} />
      ) : (
        <button
          type="button"
          title={title}
          onClick={onClick}
          className={`flex shrink-0 items-center gap-1.5 rounded-full border px-2.5 py-0.5 whitespace-nowrap hover:bg-raised ${color}`}
        >
          <Icon size={14} />
          {text}
        </button>
      )}
      <button
        type="button"
        aria-label="음성 설정"
        title="음성 설정"
        onClick={onSettings}
        className="grid size-6 place-items-center rounded hover:bg-raised hover:text-text"
      >
        <SettingsIcon />
      </button>
    </span>
  );
}

interface LiveButtonProps {
  live: LiveVoice;
  backend?: string;
  online: boolean;
  onSettings: () => void;
}

/** Starts and ends a live call; until one is set up it leads to its settings. */
function LiveButton({ live, backend, online, onSettings }: LiveButtonProps) {
  const { liveCallShortcutEnabled, liveCallShortcut } = usePreferences();
  const ready = isLiveBackend(backend);
  const shortcutHint = liveCallShortcutEnabled ? ` (${formatShortcut(liveCallShortcut)})` : "";
  return (
    <button
      type="button"
      disabled={!online && ready && !live.active}
      title={
        live.active
          ? `클릭하면 통화를 종료합니다${shortcutHint}`
          : ready
            ? `${LIVE_NAMES[backend]}와 실시간으로 통화합니다${shortcutHint}`
            : "클릭하면 라이브 통화를 설정합니다"
      }
      onClick={live.active ? live.stop : ready ? () => live.start(backend) : onSettings}
      className={`flex shrink-0 items-center gap-1.5 rounded-full border px-2.5 py-0.5 whitespace-nowrap hover:bg-raised disabled:opacity-40 ${
        live.active ? "border-shell/50 bg-shell/10 text-shell" : ready ? "border-line text-text" : "border-line"
      }`}
    >
      <PhoneIcon size={14} />
      {live.status === "connecting" ? "연결 중…" : live.active ? "통화 중" : "라이브 통화"}
    </button>
  );
}
