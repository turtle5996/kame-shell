import { useCallback, useEffect, useState, type FormEvent } from "react";
import { api } from "../api";
import type { Node, SlackBinding, SlackUpdate } from "../types";
import {
  BUTTON,
  Card,
  Empty,
  Labeled,
  LoadError,
  MONO_FIELD,
  OutcomeText,
  PRIMARY,
  Switch,
  useJob,
} from "./SettingsParts";

interface Props {
  nodes: Node[];
  online: boolean;
  active: boolean;
}

export function SlackSettings({ nodes, online, active }: Props) {
  const [bindings, setBindings] = useState<SlackBinding[]>();
  const [error, setError] = useState("");

  const load = useCallback(
    () =>
      api.slackBindings().then(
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
  const onSaved = useCallback((saved: SlackBinding) => {
    setBindings((all) => [...(all ?? []).filter((b) => b.node_id !== saved.node_id), saved]);
  }, []);

  if (!bindings || nodes.length === 0) {
    return (
      <Card title="서버별 연동" keywords="slack 슬랙 봇 토큰 앱 토큰 채널">
        {error ? (
          <LoadError what="Slack 설정을" error={error} onRetry={() => void load()} />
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
      onSaved={onSaved}
    />
  ));
}

interface BindingProps {
  node: Node;
  binding?: SlackBinding;
  online: boolean;
  onSaved: (binding: SlackBinding) => void;
}

function BindingCard({ node, binding, online, onSaved }: BindingProps) {
  // Undefined until edited, so fields follow what the server has stored.
  const [channel, setChannel] = useState<string>();
  const [token, setToken] = useState("");
  const [appToken, setAppToken] = useState("");
  const { working, outcome, run, clear } = useJob<"save" | "test" | "toggle">();

  const channelId = (channel ?? binding?.channel_id ?? "").trim();
  const secret = token.trim();
  const appSecret = appToken.trim();
  const complete =
    Boolean(secret || binding?.has_bot_token) && Boolean(appSecret || binding?.has_app_token);
  const dirty = secret !== "" || appSecret !== "" || channelId !== (binding?.channel_id ?? "");
  const busy = !online || working !== undefined;

  const save = async () => {
    const update: SlackUpdate = {
      ...(secret && { bot_token: secret }),
      ...(appSecret && { app_token: appSecret }),
      channel_id: channelId,
      ...(!binding && { enabled: true }),
    };
    onSaved(await api.saveSlack(node.id, update));
    setChannel(undefined);
    setToken("");
    setAppToken("");
  };

  return (
    <Card
      title={node.name}
      keywords="slack 슬랙 봇 토큰 앱 토큰 채널 ID 테스트"
      hint={!binding ? "연결되지 않음" : binding.enabled ? "연동 켜짐" : "연동 꺼짐"}
      action={
        <Switch
          label={`${node.name} Slack 연동`}
          checked={binding?.enabled ?? false}
          disabled={!binding || busy}
          onChange={(enabled) =>
            void run("toggle", async () => onSaved(await api.saveSlack(node.id, { enabled })))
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
        <p className="text-xs text-muted">
          💡 Slack 앱 설정에서 Socket Mode를 켜고 App-Level Token(xapp-…, connections:write)을 만드세요. Event
          Subscriptions에 app_mention, message.im(채널 전체에 응답하려면 message.channels)을 추가하고, 봇 토큰
          (xoxb-…)은 OAuth &amp; Permissions에서 받습니다. 채널 ID를 비워 두면 DM과 멘션에만 응답합니다.
        </p>
        <div className="grid grid-cols-2 gap-3">
          <Labeled label="봇 토큰 (xoxb-…)">
            {(id) => (
              <input
                id={id}
                type="password"
                autoComplete="off"
                value={token}
                onChange={(e) => {
                  setToken(e.target.value);
                  clear();
                }}
                placeholder={
                  binding?.has_bot_token
                    ? `${binding.bot_token || "저장됨"} · 바꿀 때만 입력`
                    : "xoxb-…"
                }
                className={MONO_FIELD}
              />
            )}
          </Labeled>
          <Labeled label="앱 토큰 (xapp-…)">
            {(id) => (
              <input
                id={id}
                type="password"
                autoComplete="off"
                value={appToken}
                onChange={(e) => {
                  setAppToken(e.target.value);
                  clear();
                }}
                placeholder={
                  binding?.has_app_token
                    ? `${binding.app_token || "저장됨"} · 바꿀 때만 입력`
                    : "xapp-…"
                }
                className={MONO_FIELD}
              />
            )}
          </Labeled>
        </div>
        <Labeled label="채널 ID (선택)">
          {(id) => (
            <input
              id={id}
              value={channel ?? binding?.channel_id ?? ""}
              onChange={(e) => {
                setChannel(e.target.value);
                clear();
              }}
              placeholder="C0123456789"
              spellCheck={false}
              className={MONO_FIELD}
            />
          )}
        </Labeled>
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
                return api.testSlack(node.id);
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
    </Card>
  );
}
