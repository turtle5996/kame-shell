import { useState } from "react";
import { api } from "../api";
import type { TelegramBinding, TelegramUpdate } from "../types";
import { BindingForm, IdField, SecretField, ServerBindings, type BindingCardProps, type BindingsProps } from "./ServerBindings";
import { useJob } from "./SettingsParts";

export function TelegramSettings(props: BindingsProps) {
  return (
    <ServerBindings
      {...props}
      name="Telegram"
      keywords="telegram 텔레그램 봇 토큰 채팅"
      fetchAll={api.telegramBindings}
      card={BindingCard}
    />
  );
}

function BindingCard({ node, binding, online, onSaved }: BindingCardProps<TelegramBinding>) {
  // Undefined until edited, so fields follow what the server has stored.
  const [chat, setChat] = useState<string>();
  const [token, setToken] = useState("");
  const job = useJob<"save" | "test" | "toggle">();

  const chatId = (chat ?? binding?.chat_id ?? "").trim();
  const secret = token.trim();
  const complete = Boolean(secret || binding?.has_bot_token);
  const dirty = secret !== "" || chatId !== (binding?.chat_id ?? "");

  const save = async () => {
    const update: TelegramUpdate = {
      ...(secret && { bot_token: secret }),
      chat_id: chatId,
      ...(!binding && { enabled: true }),
    };
    onSaved(await api.saveTelegram(node.id, update));
    setChat(undefined);
    setToken("");
  };

  return (
    <BindingForm
      node={node}
      binding={binding}
      name="Telegram"
      keywords="telegram 텔레그램 봇 토큰 채팅 ID 테스트"
      job={job}
      busy={!online || job.working !== undefined}
      dirty={dirty}
      complete={complete}
      save={save}
      onToggle={async (enabled) => onSaved(await api.saveTelegram(node.id, { enabled }))}
      test={() => api.testTelegram(node.id)}
    >
      <p className="text-xs text-muted">
        💡 Telegram의 @BotFather에서 /newbot으로 봇을 만들고 토큰을 붙여넣으세요. 채팅 ID를 비워 두면 봇에게
        말을 거는 모든 대화에 응답합니다.
      </p>
      <div className="grid grid-cols-[3fr_2fr] gap-3">
        <SecretField
          label="봇 토큰"
          value={token}
          stored={binding?.has_bot_token}
          masked={binding?.bot_token}
          placeholder="@BotFather가 알려준 토큰"
          onChange={(value) => {
            setToken(value);
            job.clear();
          }}
        />
        <IdField
          label="채팅 ID (선택)"
          value={chat ?? binding?.chat_id ?? ""}
          placeholder="123456789 또는 -100123…"
          onChange={(value) => {
            setChat(value);
            job.clear();
          }}
        />
      </div>
    </BindingForm>
  );
}
