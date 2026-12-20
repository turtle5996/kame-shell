import { useCallback, useEffect, useState, type FormEvent } from "react";
import { api } from "../api";
import type { Node, TelegramBinding, TelegramUpdate } from "../types";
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

export function TelegramSettings({ nodes, online, active }: Props) {
  const [bindings, setBindings] = useState<TelegramBinding[]>();
  const [error, setError] = useState("");

  const load = useCallback(
    () =>
      api.telegramBindings().then(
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
  const onSaved = useCallback((saved: TelegramBinding) => {
    setBindings((all) => [...(all ?? []).filter((b) => b.node_id !== saved.node_id), saved]);
  }, []);

  if (!bindings || nodes.length === 0) {
    return (
      <Card title="서버별 연동" keywords="telegram 텔레그램 봇 토큰 채팅">
        {error ? (
          <LoadError what="Telegram 설정을" error={error} onRetry={() => void load()} />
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
  binding?: TelegramBinding;
  online: boolean;
  onSaved: (binding: TelegramBinding) => void;
}

function BindingCard({ node, binding, online, onSaved }: BindingProps) {
  // Undefined until edited, so fields follow what the server has stored.
  const [chat, setChat] = useState<string>();
  const [token, setToken] = useState("");
  const { working, outcome, run, clear } = useJob<"save" | "test" | "toggle">();

  const chatId = (chat ?? binding?.chat_id ?? "").trim();
  const secret = token.trim();
  const complete = Boolean(secret || binding?.has_bot_token);
  const dirty = secret !== "" || chatId !== (binding?.chat_id ?? "");
  const busy = !online || working !== undefined;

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
    <Card
      title={node.name}
      keywords="telegram 텔레그램 봇 토큰 채팅 ID 테스트"
      hint={!binding ? "연결되지 않음" : binding.enabled ? "연동 켜짐" : "연동 꺼짐"}
      action={
        <Switch
          label={`${node.name} Telegram 연동`}
          checked={binding?.enabled ?? false}
          disabled={!binding || busy}
          onChange={(enabled) =>
            void run("toggle", async () => onSaved(await api.saveTelegram(node.id, { enabled })))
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
          💡 Telegram의 @BotFather에서 /newbot으로 봇을 만들고 토큰을 붙여넣으세요. 채팅 ID를 비워 두면 봇에게
          말을 거는 모든 대화에 응답합니다.
        </p>
        <div className="grid grid-cols-[3fr_2fr] gap-3">
          <Labeled label="봇 토큰">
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
                    : "@BotFather가 알려준 토큰"
                }
                className={MONO_FIELD}
              />
            )}
          </Labeled>
          <Labeled label="채팅 ID (선택)">
            {(id) => (
              <input
                id={id}
                value={chat ?? binding?.chat_id ?? ""}
                onChange={(e) => {
                  setChat(e.target.value);
                  clear();
                }}
                placeholder="123456789 또는 -100123…"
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
                return api.testTelegram(node.id);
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
