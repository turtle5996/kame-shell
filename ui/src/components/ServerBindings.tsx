import { useCallback, useEffect, useState, type FormEvent, type ReactNode } from "react";
import type { Node } from "../types";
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
  type Outcome,
} from "./SettingsParts";

export interface BindingsProps {
  nodes: Node[];
  online: boolean;
  active: boolean;
}

interface Binding {
  node_id: string;
  enabled: boolean;
}

export interface BindingCardProps<B extends Binding> {
  node: Node;
  binding?: B;
  online: boolean;
  active: boolean;
  onSaved: (binding: B) => void;
}

interface Props<B extends Binding> extends BindingsProps {
  /** The messenger, such as "Slack". */
  name: string;
  keywords: string;
  /** Must stay the same function. */
  fetchAll: () => Promise<B[] | null>;
  card: (props: BindingCardProps<B>) => ReactNode;
}

/** One card per server with its connection to a messenger. */
export function ServerBindings<B extends Binding>({ nodes, online, active, name, keywords, fetchAll, card: BindingCard }: Props<B>) {
  const [bindings, setBindings] = useState<B[]>();
  const [error, setError] = useState("");

  const load = useCallback(
    () =>
      fetchAll().then(
        (all) => {
          setBindings(all ?? []);
          setError("");
        },
        (e: Error) => setError(e.message),
      ),
    [fetchAll],
  );
  useEffect(() => {
    if (active && online) void load();
  }, [active, online, load]);
  const onSaved = useCallback((saved: B) => {
    setBindings((all) => [...(all ?? []).filter((b) => b.node_id !== saved.node_id), saved]);
  }, []);

  if (!bindings || nodes.length === 0) {
    return (
      <Card title="서버별 연동" keywords={keywords}>
        {error ? (
          <LoadError what={`${name} 설정을`} error={error} onRetry={() => void load()} />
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

type BindingJob = ReturnType<typeof useJob<"save" | "test" | "toggle">>;

interface FormProps {
  node: Node;
  binding?: Binding;
  /** The messenger, such as "Slack". */
  name: string;
  keywords: string;
  job: BindingJob;
  busy: boolean;
  /** There are edits to save. */
  dirty: boolean;
  /** Everything needed to connect is there. */
  complete: boolean;
  save: () => Promise<void>;
  onToggle: (enabled: boolean) => Promise<void>;
  test: () => Promise<Outcome>;
  /** The fields. */
  children: ReactNode;
  /** Below the form. */
  after?: ReactNode;
}

/** The card of one server: a switch, the fields, and buttons to test and save them. */
export function BindingForm(props: FormProps) {
  const { node, binding, name, keywords, job, busy, dirty, complete, save, onToggle, test, children, after } = props;
  const { working, outcome, run } = job;
  return (
    <Card
      title={node.name}
      keywords={keywords}
      hint={!binding ? "연결되지 않음" : binding.enabled ? "연동 켜짐" : "연동 꺼짐"}
      action={
        <Switch
          label={`${node.name} ${name} 연동`}
          checked={binding?.enabled ?? false}
          disabled={!binding || busy}
          onChange={(enabled) => void run("toggle", () => onToggle(enabled))}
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
        {children}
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
                return test();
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
      {after}
    </Card>
  );
}

interface FieldProps {
  label: string;
  value: string;
  placeholder: string;
  onChange: (value: string) => void;
}

/** What is stored is only shown masked, in the place of the placeholder. */
export function SecretField({ label, value, stored, masked, placeholder, onChange }: FieldProps & { stored?: boolean; masked?: string | null }) {
  return (
    <Labeled label={label}>
      {(id) => (
        <input
          id={id}
          type="password"
          autoComplete="off"
          value={value}
          onChange={(e) => onChange(e.target.value)}
          placeholder={stored ? `${masked || "저장됨"} · 바꿀 때만 입력` : placeholder}
          className={MONO_FIELD}
        />
      )}
    </Labeled>
  );
}

/** The ID of a channel or chat. */
export function IdField({ label, value, placeholder, numeric, onChange }: FieldProps & { numeric?: boolean }) {
  return (
    <Labeled label={label}>
      {(id) => (
        <input
          id={id}
          inputMode={numeric ? "numeric" : undefined}
          value={value}
          onChange={(e) => onChange(e.target.value)}
          placeholder={placeholder}
          spellCheck={false}
          className={MONO_FIELD}
        />
      )}
    </Labeled>
  );
}
