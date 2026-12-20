import { useCallback, useEffect, useId, useState, type FormEvent } from "react";
import { api } from "../api";
import type {
  DiscordBinding,
  DiscordMode,
  DiscordUpdate,
  DiscordVoiceGuild,
  DiscordVoiceStatus,
  Node,
} from "../types";
import {
  BUTTON,
  Card,
  Empty,
  FIELD,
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
        <VoiceChannel node={node} binding={binding} online={online} active={active} onSaved={onSaved} />
      )}
    </Card>
  );
}

const VOICE_CHECK_MS = 5000;

/** Lets the node's bot into a voice channel. The status is only asked for while this is open. */
function VoiceChannel({
  node,
  binding,
  online,
  active,
  onSaved,
}: {
  node: Node;
  binding: DiscordBinding;
  online: boolean;
  active: boolean;
  onSaved: (binding: DiscordBinding) => void;
}) {
  const [open, setOpen] = useState(false);
  const [status, setStatus] = useState<DiscordVoiceStatus>();
  const [error, setError] = useState("");
  const [guilds, setGuilds] = useState<DiscordVoiceGuild[]>();
  const [channelsError, setChannelsError] = useState("");
  const [loadingChannels, setLoadingChannels] = useState(false);
  const [manualMode, setManualMode] = useState(false);
  // Undefined until edited, so fields follow the saved default or active channel.
  const [guild, setGuild] = useState<string>();
  const [channel, setChannel] = useState<string>();
  const { working, outcome, run, clear } = useJob<"join" | "leave" | "save" | "follow">();
  const id = useId();

  const path = `/integrations/discord/${encodeURIComponent(node.id)}/voice`;
  const loadStatus = useCallback(
    () =>
      voiceCall<DiscordVoiceStatus>("GET", `${path}/status`).then(
        (found) => {
          setStatus(found);
          setError("");
        },
        (e: Error) => setError(e.message),
      ),
    [path],
  );
  const loadChannels = useCallback(() => {
    setLoadingChannels(true);
    setChannelsError("");
    return api.discordVoiceChannels(node.id).then(
      (res) => {
        setGuilds(res?.guilds ?? []);
        setChannelsError("");
      },
      (e: Error) => setChannelsError(e.message),
    ).finally(() => setLoadingChannels(false));
  }, [node.id]);

  // Joining and leaving also happen in Discord, which nothing announces here.
  const watching = open && active && online && working === undefined;
  useEffect(() => {
    if (!watching) return;
    void loadStatus();
    const timer = setInterval(() => void loadStatus(), VOICE_CHECK_MS);
    return () => clearInterval(timer);
  }, [watching, loadStatus]);

  useEffect(() => {
    if (open && active && online && guilds === undefined && !loadingChannels) {
      void loadChannels();
    }
  }, [open, active, online, guilds, loadingChannels, loadChannels]);

  const connected = status?.connected ?? false;
  const savedGuild = binding.voice_guild_id ?? "";
  const savedChannel = binding.voice_channel_id ?? "";
  const guildId = (guild ?? (savedGuild || status?.guild_id) ?? "").trim();
  const channelId = (channel ?? (savedChannel || status?.channel_id) ?? "").trim();
  const selectedGuild = guilds?.find((g) => g.id === guildId);
  const availableChannels = selectedGuild?.channels ?? [];
  const busy = !online || working !== undefined;
  const installing = status?.bridge_installing === true;
  const missing = status?.bridge_installed === false;
  const defaultsDirty = guildId !== savedGuild || channelId !== savedChannel;

  const request = (name: "join" | "leave", message: string, body: unknown) =>
    void run(name, async () => {
      const next = await voiceCall<DiscordVoiceStatus>("POST", `${path}/${name}`, body);
      if (next) setStatus(next);
      return { ok: true, message };
    });

  const saveDefaults = () =>
    void run("save", async () => {
      const updated = await api.saveDiscord(node.id, {
        mode: binding.mode,
        voice_guild_id: guildId,
        voice_channel_id: channelId,
      });
      onSaved(updated);
      setGuild(undefined);
      setChannel(undefined);
      return { ok: true, message: "기본 음성 채널을 저장했습니다." };
    });

  const toggleAutoFollow = (enabled: boolean) =>
    void run("follow", async () => {
      const updated = await api.saveDiscord(node.id, {
        mode: binding.mode,
        voice_guild_id: guildId,
        voice_channel_id: channelId,
        voice_auto_follow: enabled,
      });
      onSaved(updated);
      setGuild(undefined);
      setChannel(undefined);
      return {
        ok: true,
        message: enabled ? "자동 따라 들어가기를 켰습니다." : "자동 따라 들어가기를 껐습니다.",
      };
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
              if (guildId && channelId && !busy && !installing) {
                request("join", "음성방에 입장했습니다.", {
                  guild_id: guildId,
                  channel_id: channelId,
                });
              }
            }}
          >
            {error ? (
              <p role="alert" className="selectable text-xs break-words text-danger">
                음성방 상태를 불러오지 못했습니다: {error}
              </p>
            ) : (
              <p className="text-xs text-muted">
                음성 브리지:{" "}
                {status
                  ? installing
                    ? "설치 중…"
                    : missing
                      ? "미설치 (입장 시 자동 설치됩니다)"
                      : "설치됨"
                  : online
                    ? "확인 중…"
                    : "서버에 연결되면 표시됩니다."}
              </p>
            )}
            {!error && status?.install_error && (
              <p role="alert" className="selectable text-xs break-words text-danger">
                브리지 설치 오류: {status.install_error}
              </p>
            )}
            {!error && status?.error && (
              <p role="alert" className="selectable text-xs break-words text-danger">
                {status.error}
              </p>
            )}
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs text-muted">
                {manualMode
                  ? "서버와 음성 채널의 숫자 ID를 직접 입력합니다."
                  : "봇이 참여 중인 서버의 음성 채널을 선택하세요."}
              </span>
              <div className="flex items-center gap-2">
                {!manualMode && (
                  <button
                    type="button"
                    disabled={!online || loadingChannels}
                    onClick={() => void loadChannels()}
                    className={BUTTON}
                  >
                    {loadingChannels ? "불러오는 중…" : "새로고침"}
                  </button>
                )}
                <button
                  type="button"
                  onClick={() => setManualMode((v) => !v)}
                  className={BUTTON}
                >
                  {manualMode ? "목록에서 선택" : "직접 ID 입력"}
                </button>
              </div>
            </div>
            {!manualMode && channelsError && (
              <p role="alert" className="selectable text-xs break-words text-danger">
                음성 채널 목록을 불러오지 못했습니다: {channelsError}
              </p>
            )}
            {manualMode ? (
              <div className="grid grid-cols-2 gap-3">
                <Labeled label="서버(Guild) ID">
                  {(field) => (
                    <input
                      id={field}
                      inputMode="numeric"
                      value={guildId}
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
                      value={channelId}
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
            ) : (
              <div className="grid grid-cols-2 gap-3">
                <Labeled label="Discord 서버">
                  {(field) => (
                    <select
                      id={field}
                      value={guildId}
                      disabled={busy || loadingChannels}
                      onChange={(e) => {
                        const nextGuild = e.target.value;
                        setGuild(nextGuild);
                        const firstCh =
                          guilds?.find((g) => g.id === nextGuild)?.channels[0]?.id ?? "";
                        setChannel(firstCh);
                        clear();
                      }}
                      className={FIELD}
                    >
                      <option value="">
                        {loadingChannels
                          ? "불러오는 중…"
                          : guilds && guilds.length === 0
                            ? "참여 중인 서버 없음"
                            : "서버 선택"}
                      </option>
                      {guilds?.map((g) => (
                        <option key={g.id} value={g.id}>
                          {g.name}
                        </option>
                      ))}
                      {guildId && !selectedGuild && (
                        <option value={guildId}>ID: {guildId}</option>
                      )}
                    </select>
                  )}
                </Labeled>
                <Labeled label="음성 채널">
                  {(field) => (
                    <select
                      id={field}
                      value={channelId}
                      disabled={busy || loadingChannels || !guildId}
                      onChange={(e) => {
                        setChannel(e.target.value);
                        clear();
                      }}
                      className={FIELD}
                    >
                      <option value="">
                        {!guildId
                          ? "서버를 먼저 선택하세요"
                          : availableChannels.length === 0
                            ? "음성 채널 없음"
                            : "채널 선택 (선택 안 함 = 서버 전체)"}
                      </option>
                      {availableChannels.map((ch) => (
                        <option key={ch.id} value={ch.id}>
                          🔊 {ch.name}
                        </option>
                      ))}
                      {channelId && !availableChannels.some((ch) => ch.id === channelId) && (
                        <option value={channelId}>ID: {channelId}</option>
                      )}
                    </select>
                  )}
                </Labeled>
              </div>
            )}
            <div className="flex items-center justify-between gap-3 rounded-lg border border-line/70 px-3 py-2">
              <div className="min-w-0">
                <div className="text-xs font-medium">자동 따라 들어가기</div>
                <p className="text-[11px] text-muted">
                  사용자가 선택한 음성 채널에 들어가면 봇이 자동으로 입장하고, 모두 나가면 퇴장합니다.
                </p>
              </div>
              <Switch
                label={`${node.name} 음성 채널 자동 따라 들어가기`}
                checked={binding.voice_auto_follow ?? false}
                disabled={busy || (!guildId && !channelId && !binding.voice_auto_follow)}
                onChange={toggleAutoFollow}
              />
            </div>
            <div className="flex items-center gap-2">
              <OutcomeText outcome={outcome} className="min-w-0 flex-1" />
              <button
                type="button"
                disabled={!defaultsDirty || busy}
                onClick={saveDefaults}
                className={BUTTON}
              >
                {working === "save" ? "저장 중…" : "기본 채널 저장"}
              </button>
              <button
                type="button"
                disabled={!connected || busy}
                onClick={() => request("leave", "음성방에서 퇴장했습니다.", {})}
                className={BUTTON}
              >
                {working === "leave" ? "퇴장 중…" : "퇴장"}
              </button>
              <button
                type="submit"
                disabled={!guildId || !channelId || busy || installing}
                className={PRIMARY}
              >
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
