import { useCallback, useEffect, useId, useState, type FormEvent } from "react";
import { api } from "../api";
import type { DiscordBinding, DiscordMode, DiscordUpdate, Node } from "../types";
import {
  BUTTON,
  Card,
  Empty,
  Labeled,
  LoadError,
  MONO_FIELD,
  OutcomeText,
  PRIMARY,
  Segmented,
  Switch,
  useJob,
} from "./SettingsParts";
import { voiceCall } from "./VoiceSettings";

interface Props {
  nodes: Node[];
  online: boolean;
  active: boolean;
}

export function DiscordSettings({ nodes, online, active }: Props) {
  const [bindings, setBindings] = useState<DiscordBinding[]>();
  const [error, setError] = useState("");

  const load = useCallback(
    () =>
      api.discordBindings().then(
        (all) => {
          setBindings(all ?? []);
          setError("");
        },
        (e: Error) => setError(e.message),
      ),
    [],
  );
  useEffect(() => {
    if (active && online) void load();
  }, [active, online, load]);
  const onSaved = useCallback((saved: DiscordBinding) => {
    setBindings((all) => [...(all ?? []).filter((b) => b.node_id !== saved.node_id), saved]);
  }, []);

  if (!bindings || nodes.length === 0) {
    return (
      <Card title="서버별 연동" keywords="webhook 봇 토큰 채널">
        {error ? (
          <LoadError what="Discord 설정을" error={error} onRetry={() => void load()} />
        ) : (
          <Empty>{!online ? "서버에 연결되면 표시됩니다." : bindings ? "등록된 서버가 없습니다." : "불러오는 중…"}</Empty>
        )}
      </Card>
    );
  }
  return nodes.map((node) => (
    <BindingCard
      key={node.id}
      node={node}
      binding={bindings.find((b) => b.node_id === node.id)}
      online={online}
      active={active}
      onSaved={onSaved}
    />
  ));
}

const MODE_HINTS: Record<DiscordMode, string> = {
  webhook: "채널에 서버 이름으로 메시지를 보냅니다. Discord 채널 설정 › 연동에서 Webhook URL을 만드세요.",
  bot_token: "서버가 자기 봇으로 직접 접속해, Main Host가 꺼져 있어도 응답할 수 있습니다.",
};

interface BindingProps {
  node: Node;
  binding?: DiscordBinding;
  online: boolean;
  active: boolean;
  onSaved: (binding: DiscordBinding) => void;
}

function BindingCard({ node, binding, online, active, onSaved }: BindingProps) {
  // Undefined until edited, so fields follow what the server has stored.
  const [chosenMode, setMode] = useState<DiscordMode>();
  const [channel, setChannel] = useState<string>();
  const [webhook, setWebhook] = useState("");
  const [token, setToken] = useState("");
  const { working, outcome, run, clear } = useJob<"save" | "test" | "toggle">();

  const mode = chosenMode ?? binding?.mode ?? "webhook";
  const channelId = (channel ?? binding?.channel_id ?? "").trim();
  const secret = (mode === "webhook" ? webhook : token).trim();
  const stored = mode === "webhook" ? binding?.has_webhook : binding?.has_bot_token;
  const masked = mode === "webhook" ? binding?.webhook_masked : binding?.bot_token_masked;
  const complete = Boolean(secret || stored) && (mode === "webhook" || channelId !== "");
  const dirty =
    secret !== "" || (binding && mode !== binding.mode) || channelId !== (binding?.channel_id ?? "");
  const busy = !online || working !== undefined;

  const save = async () => {
    const update: DiscordUpdate = {
      mode,
      ...(secret && (mode === "webhook" ? { webhook_url: secret } : { bot_token: secret })),
      channel_id: channelId,
      ...(!binding && { enabled: true }),
    };
    onSaved(await api.saveDiscord(node.id, update));
    setMode(undefined);
    setChannel(undefined);
    if (mode === "webhook") setWebhook("");
    else setToken("");
  };

  return (
    <Card
      title={node.name}
      keywords="discord webhook 봇 토큰 채널 테스트 실시간 음성채팅방 /join /leave"
      hint={!binding ? "연결되지 않음" : binding.enabled ? "연동 켜짐" : "연동 꺼짐"}
      action={
        <Switch
          label={`${node.name} Discord 연동`}
          checked={binding?.enabled ?? false}
          disabled={!binding || busy}
          onChange={(enabled) =>
            void run("toggle", async () =>
              onSaved(await api.saveDiscord(node.id, { mode: binding!.mode, enabled })),
            )
          }
        />
      }
    >
      <form
        className="space-y-3 px-4 py-3"
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          if (dirty && complete && !busy) {
            void run("save", async () => {
              await save();
              return { ok: true, message: "저장했습니다." };
            });
          }
        }}
      >
        <div className="flex items-center gap-4">
          <p className="min-w-0 flex-1 text-xs text-muted">{MODE_HINTS[mode]}</p>
          <Segmented
            label={`${node.name} 연동 방식`}
            value={mode}
            disabled={busy}
            options={[
              ["webhook", "Webhook"],
              ["bot_token", "독립 봇 토큰"],
            ]}
            onChange={(value) => {
              setMode(value);
              clear();
            }}
          />
        </div>
        {mode === "bot_token" && (
          <p className="text-xs text-muted">
            💡 양방향 채팅 및 상시 온라인을 위해 Discord Developer Portal → Bot → Privileged Gateway
            Intents에서 'Message Content Intent'를 켜주세요.
          </p>
        )}
        <div className="grid grid-cols-[3fr_2fr] gap-3">
          <Labeled label={mode === "webhook" ? "Webhook URL" : "봇 토큰"}>
            {(id) => (
              // Keyed, so a token is never shown in the field of the other kind.
              <input
                key={mode}
                id={id}
                type="password"
                autoComplete="off"
                value={mode === "webhook" ? webhook : token}
                onChange={(e) => {
                  (mode === "webhook" ? setWebhook : setToken)(e.target.value);
                  clear();
                }}
                placeholder={
                  stored
                    ? `${masked || "저장됨"} · 바꿀 때만 입력`
                    : mode === "webhook"
                      ? "https://discord.com/api/webhooks/…"
                      : "Discord 개발자 포털의 봇 토큰"
                }
                className={MONO_FIELD}
              />
            )}
          </Labeled>
          <Labeled label={mode === "webhook" ? "채널 ID (선택)" : "채널 ID"}>
            {(id) => (
              <input
                id={id}
                inputMode="numeric"
                value={channel ?? binding?.channel_id ?? ""}
                onChange={(e) => {
                  setChannel(e.target.value);
                  clear();
                }}
                placeholder="123456789012345678"
                spellCheck={false}
                className={MONO_FIELD}
              />
            )}
          </Labeled>
        </div>
        <div className="flex items-center gap-2">
          <OutcomeText outcome={outcome} className="min-w-0 flex-1" />
          <button
            type="button"
            disabled={!complete || busy}
            title={dirty ? "변경한 내용을 저장한 뒤 테스트합니다" : undefined}
            onClick={() =>
              void run("test", async () => {
                // The server tests what it has stored, so edits are saved first.
                if (dirty) await save();
                return api.testDiscord(node.id);
              })
            }
            className={BUTTON}
          >
            {working === "test" ? "테스트 중…" : dirty ? "저장 후 테스트" : "테스트"}
          </button>
          <button type="submit" disabled={!dirty || !complete || busy} className={PRIMARY}>
            {working === "save" ? "저장 중…" : "저장"}
          </button>
        </div>
      </form>
      {binding?.mode === "bot_token" && binding.has_bot_token && (
        <VoiceChannel node={node} online={online} active={active} />
      )}
    </Card>
  );
}

const VOICE_CHECK_MS = 5000;

interface VoiceStatus {
  connected: boolean;
  bridge_installed: boolean;
  guild_id?: string | null;
  channel_id?: string | null;
  error?: string | null;
}

/** Lets the node's bot into a voice channel. The status is only asked for while this is open. */
function VoiceChannel({ node, online, active }: { node: Node; online: boolean; active: boolean }) {
  const [open, setOpen] = useState(false);
  const [status, setStatus] = useState<VoiceStatus>();
  const [error, setError] = useState("");
  // Undefined until edited, so fields follow the channel the bot is in.
  const [guild, setGuild] = useState<string>();
  const [channel, setChannel] = useState<string>();
  const { working, outcome, run, clear } = useJob<"join" | "leave">();
  const id = useId();

  const path = `/integrations/discord/${encodeURIComponent(node.id)}/voice`;
  const load = useCallback(
    () =>
      voiceCall<VoiceStatus>("GET", `${path}/status`).then(
        (found) => {
          setStatus(found);
          setError("");
        },
        (e: Error) => setError(e.message),
      ),
    [path],
  );
  // Joining and leaving also happen in Discord, which nothing announces here.
  const watching = open && active && online && working === undefined;
  useEffect(() => {
    if (!watching) return;
    void load();
    const timer = setInterval(() => void load(), VOICE_CHECK_MS);
    return () => clearInterval(timer);
  }, [watching, load]);

  const connected = status?.connected ?? false;
  const guildId = (guild ?? status?.guild_id ?? "").trim();
  const channelId = (channel ?? status?.channel_id ?? "").trim();
  const busy = !online || working !== undefined;
  const missing = status?.bridge_installed === false;

  const request = (name: "join" | "leave", message: string, body: unknown) =>
    void run(name, async () => {
      await voiceCall("POST", `${path}/${name}`, body);
      return { ok: true, message };
    });

  return (
    <div>
      <button
        type="button"
        aria-expanded={open}
        aria-controls={id}
        onClick={() => setOpen(!open)}
        className="flex w-full items-center gap-2 rounded-b-xl px-4 py-3 text-left hover:bg-raised"
      >
        <span aria-hidden className={`text-muted transition-transform ${open ? "rotate-90" : ""}`}>
          ›
        </span>
        <span className="min-w-0 flex-1 font-medium">실시간 음성채팅방 (/join · /leave)</span>
        {status && !error && online && (
          <span
            className={`flex shrink-0 items-center gap-1.5 rounded-full border px-2 text-[11px] leading-5 ${
              connected ? "border-shell/50 text-shell" : "border-line text-muted"
            }`}
          >
            <span aria-hidden className="size-1.5 rounded-full bg-current" />
            {connected ? "통화방 접속 중" : "대기 중"}
          </span>
        )}
      </button>
      <div id={id} hidden={!open}>
        {open && (
          <form
            className="space-y-3 px-4 pb-3"
            onSubmit={(e: FormEvent) => {
              e.preventDefault();
              if (guildId && channelId && !busy && !missing) {
                request("join", "음성방에 입장했습니다.", { guild_id: guildId, channel_id: channelId });
              }
            }}
          >
            {error ? (
              <p role="alert" className="selectable text-xs break-words text-danger">
                음성방 상태를 불러오지 못했습니다: {error}
              </p>
            ) : (
              <p className={`text-xs ${missing ? "text-danger" : "text-muted"}`}>
                음성 브리지:{" "}
                {status
                  ? missing
                    ? "설치되지 않음. 이 서버에 설치해야 입장할 수 있습니다."
                    : "설치됨"
                  : online
                    ? "확인 중…"
                    : "서버에 연결되면 표시됩니다."}
              </p>
            )}
            {!error && status?.error && (
              <p role="alert" className="selectable text-xs break-words text-danger">
                {status.error}
              </p>
            )}
            <div className="grid grid-cols-2 gap-3">
              <Labeled label="서버(Guild) ID">
                {(field) => (
                  <input
                    id={field}
                    inputMode="numeric"
                    value={guild ?? status?.guild_id ?? ""}
                    onChange={(e) => {
                      setGuild(e.target.value);
                      clear();
                    }}
                    placeholder="123456789012345678"
                    spellCheck={false}
                    className={MONO_FIELD}
                  />
                )}
              </Labeled>
              <Labeled label="음성 채널 ID">
                {(field) => (
                  <input
                    id={field}
                    inputMode="numeric"
                    value={channel ?? status?.channel_id ?? ""}
                    onChange={(e) => {
                      setChannel(e.target.value);
                      clear();
                    }}
                    placeholder="123456789012345678"
                    spellCheck={false}
                    className={MONO_FIELD}
                  />
                )}
              </Labeled>
            </div>
            <div className="flex items-center gap-2">
              <OutcomeText outcome={outcome} className="min-w-0 flex-1" />
              <button
                type="button"
                disabled={!connected || busy}
                onClick={() => request("leave", "음성방에서 퇴장했습니다.", {})}
                className={BUTTON}
              >
                {working === "leave" ? "퇴장 중…" : "퇴장"}
              </button>
              <button type="submit" disabled={!guildId || !channelId || busy || missing} className={PRIMARY}>
                {working === "join" ? "입장 중…" : "음성방 입장"}
              </button>
            </div>
            <p className="text-xs text-muted">
              Discord 채팅창에서 <code className="selectable font-mono">!join &lt;음성채널ID&gt;</code> /{" "}
              <code className="selectable font-mono">!leave</code>로도 바로 입장·퇴장할 수 있습니다.
            </p>
          </form>
        )}
      </div>
    </div>
  );
}
