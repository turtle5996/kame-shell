import { useState } from "react";
import { api } from "../api";
import type { SlackBinding, SlackUpdate } from "../types";
import { BindingForm, IdField, SecretField, ServerBindings, type BindingCardProps, type BindingsProps } from "./ServerBindings";
import { useJob } from "./SettingsParts";

export function SlackSettings(props: BindingsProps) {
  return (
    <ServerBindings
      {...props}
      name="Slack"
      keywords="slack 슬랙 봇 토큰 앱 토큰 채널"
      fetchAll={api.slackBindings}
      card={BindingCard}
    />
  );
}

function BindingCard({ node, binding, online, onSaved }: BindingCardProps<SlackBinding>) {
  // Undefined until edited, so fields follow what the server has stored.
  const [channel, setChannel] = useState<string>();
  const [token, setToken] = useState("");
  const [appToken, setAppToken] = useState("");
  const job = useJob<"save" | "test" | "toggle">();

  const channelId = (channel ?? binding?.channel_id ?? "").trim();
  const secret = token.trim();
  const appSecret = appToken.trim();
  const complete =
    Boolean(secret || binding?.has_bot_token) && Boolean(appSecret || binding?.has_app_token);
  const dirty = secret !== "" || appSecret !== "" || channelId !== (binding?.channel_id ?? "");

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
    <BindingForm
      node={node}
      binding={binding}
      name="Slack"
      keywords="slack 슬랙 봇 토큰 앱 토큰 채널 ID 테스트"
      job={job}
      busy={!online || job.working !== undefined}
      dirty={dirty}
      complete={complete}
      save={save}
      onToggle={async (enabled) => onSaved(await api.saveSlack(node.id, { enabled }))}
      test={() => api.testSlack(node.id)}
    >
      <p className="text-xs text-muted">
        💡 Slack 앱 설정에서 Socket Mode를 켜고 App-Level Token(xapp-…, connections:write)을 만드세요. Event
        Subscriptions에 app_mention, message.im(채널 전체에 응답하려면 message.channels)을 추가하고, 봇 토큰
        (xoxb-…)은 OAuth &amp; Permissions에서 받습니다. 채널 ID를 비워 두면 DM과 멘션에만 응답합니다.
      </p>
      <div className="grid grid-cols-2 gap-3">
        <SecretField
          label="봇 토큰 (xoxb-…)"
          value={token}
          stored={binding?.has_bot_token}
          masked={binding?.bot_token}
          placeholder="xoxb-…"
          onChange={(value) => {
            setToken(value);
            job.clear();
          }}
        />
        <SecretField
          label="앱 토큰 (xapp-…)"
          value={appToken}
          stored={binding?.has_app_token}
          masked={binding?.app_token}
          placeholder="xapp-…"
          onChange={(value) => {
            setAppToken(value);
            job.clear();
          }}
        />
      </div>
      <IdField
        label="채널 ID (선택)"
        value={channel ?? binding?.channel_id ?? ""}
        placeholder="C0123456789"
        onChange={(value) => {
          setChannel(value);
          job.clear();
        }}
      />
    </BindingForm>
  );
}
