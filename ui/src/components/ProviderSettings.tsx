import { useCallback, useEffect, useId, useState, type FormEvent, type ReactNode } from "react";
import { api } from "../api";
import type { BackendType, Node, ProviderStatus, ProviderTest, ProviderUpdate } from "../types";

interface Family {
  name: string;
  color: string;
  /** Always offered, even when the server does not list them. */
  providers: [provider: string, backend: BackendType][];
  matches: RegExp;
}

const FAMILIES: Family[] = [
  {
    name: "Claude",
    color: "#f59e0b",
    providers: [
      ["claude-cli", "cli"],
      ["anthropic", "api"],
    ],
    matches: /claude|anthropic/,
  },
  {
    name: "Codex / OpenAI",
    color: "#34d399",
    providers: [
      ["codex-cli", "cli"],
      ["openai", "api"],
    ],
    matches: /codex|openai/,
  },
  {
    name: "Antigravity",
    color: "#60a5fa",
    providers: [["agy-cli", "cli"]],
    matches: /^agy|antigravity/,
  },
  {
    name: "OpenCode",
    color: "#f472b6",
    providers: [["opencode-cli", "cli"]],
    matches: /opencode/,
  },
  { name: "Local LLM", color: "#a855f7", providers: [["ollama", "local"]], matches: /./ },
];
/** The color of the AI that a provider belongs to. */
export const familyColor = (provider: string) =>
  FAMILIES.find((f) => f.matches.test(provider.toLowerCase()))!.color;

/** Servers still report these, but Antigravity is offered in their place. */
const HIDDEN = /gemini|google/;
const LOCAL_NAMES: Record<string, string> = {
  ollama: "Ollama",
  llamacpp: "llama.cpp",
  vllm: "vLLM",
  mlx: "MLX",
};
const BASE_URLS: Record<string, string> = { ollama: "http://localhost:11434" };
const FIELD =
  "w-full rounded-lg border border-line bg-raised px-3 py-1.5 font-mono text-xs leading-5 placeholder:text-muted";

const ALERT_BUTTON = "shrink-0 rounded-md border border-line px-2.5 py-1 hover:bg-line";

const missing = (provider: string, backend_type: BackendType): ProviderStatus => ({
  provider,
  backend_type,
  configured: false,
  has_api_key: false,
});

/** Sorts what the server reports into one card per AI. */
function group(reports: ProviderStatus[]) {
  const all = reports.filter((s) => !HIDDEN.test(s.provider));
  const familyOf = (s: ProviderStatus) => FAMILIES.find((f) => f.matches.test(s.provider))!;
  return FAMILIES.map((family) => {
    const reported = all.filter((s) => familyOf(s) === family);
    const listed = family.providers.map(
      ([provider, backend]) =>
        reported.find((s) => s.provider === provider) ?? missing(provider, backend),
    );
    return { family, providers: [...listed, ...reported.filter((s) => !listed.includes(s))] };
  });
}

interface Props {
  /** The Main Host first. */
  nodes: Node[];
  /** Server to start with; the Main Host when omitted. */
  initialId?: string;
  online: boolean;
  /** The section is showing. */
  active: boolean;
  /** Reloads servers and AIs. */
  onRefresh: () => Promise<void>;
  onShowNodes: () => void;
}

export function ProviderSettings({ nodes, initialId, online, ...rest }: Props) {
  const [chosenId, setChosenId] = useState(initialId);
  const radios = useId();
  // The chosen server may be deleted while the settings are open.
  const node = nodes.find((n) => n.id === chosenId) ?? nodes[0];
  if (!node) {
    return (
      <p className="text-muted">
        {online ? "등록된 서버가 없습니다." : "Main Host에 연결되면 AI 프로바이더가 여기에 표시됩니다."}
      </p>
    );
  }
  return (
    // Keyed, so a key typed for one server can never be saved to another.
    <ServerProviders key={node.id} node={node} online={online} {...rest}>
      <div role="radiogroup" aria-label="서버 선택" className="flex min-w-0 flex-1 flex-wrap gap-1.5">
        {nodes.map((n) => {
          const up = online && n.mode !== "offline";
          return (
            <label
              key={n.id}
              title={`${n.name} · ${up ? "온라인" : "오프라인"}`}
              className="flex max-w-full cursor-pointer items-center gap-2 rounded-full border border-line px-3 py-1 text-xs text-muted hover:text-text has-checked:border-shell has-checked:bg-line has-checked:text-text has-focus-visible:outline-2 has-focus-visible:outline-shell"
            >
              <input
                type="radio"
                name={radios}
                className="sr-only"
                checked={n.id === node.id}
                onChange={() => setChosenId(n.id)}
              />
              <span
                className={`size-2 shrink-0 rounded-full ${up ? "bg-shell" : "bg-muted/50"}`}
                aria-hidden
              />
              <span className="truncate">
                {n.name}
                {n.is_main_host && " (Main)"}
              </span>
              <span className="sr-only">{up ? "온라인" : "오프라인"}</span>
            </label>
          );
        })}
      </div>
    </ServerProviders>
  );
}

type ServerProps = Pick<Props, "online" | "active" | "onRefresh" | "onShowNodes"> & {
  node: Node;
  /** The server selector. */
  children: ReactNode;
};

function ServerProviders({ node, online, active, onRefresh, onShowNodes, children }: ServerProps) {
  const [providers, setProviders] = useState<ProviderStatus[]>();
  const [error, setError] = useState("");
  const [scanning, setScanning] = useState(false);
  const [scan, setScan] = useState<ProviderTest>();

  const load = useCallback(async () => {
    try {
      setProviders((await api.providers(node.id)) ?? []);
      setError("");
    } catch (e) {
      setError((e as Error).message);
    }
  }, [node.id]);
  // Again on every visit: a token or connection may have been fixed in the server settings.
  useEffect(() => {
    if (active && online) void load();
  }, [active, online, load]);

  const discover = useCallback(async () => {
    setScanning(true);
    setScan(undefined);
    try {
      await api.discover(node.id);
      await Promise.all([load(), onRefresh()]);
      setScan({ ok: true, message: "탐색을 마쳤습니다." });
    } catch (e) {
      setScan({ ok: false, message: (e as Error).message });
    } finally {
      setScanning(false);
    }
  }, [node.id, load, onRefresh]);

  // Saving may add or remove an AI on the server. The save itself has
  // succeeded by then, so a failed refresh must not look like a failed save.
  const onSaved = useCallback(async () => {
    await Promise.all([load(), onRefresh().catch(() => undefined)]);
  }, [load, onRefresh]);

  const unreachable =
    !node.is_main_host &&
    (node.mode === "offline" || node.has_api_token === false || Boolean(error));

  return (
    <div className="space-y-3">
      <div className="flex items-start gap-3">
        {children}
        <button
          type="button"
          disabled={!online || scanning}
          onClick={() => void discover()}
          title={`${node.name}에 설치된 AI CLI를 다시 찾습니다`}
          className="shrink-0 rounded-md border border-line px-3 py-1 hover:bg-line disabled:opacity-40"
        >
          {scanning ? "탐색 중…" : "이 서버 AI 자동 탐색"}
        </button>
      </div>
      <p
        role="status"
        className={`selectable text-xs break-words empty:hidden ${scan?.ok ? "text-shell" : "text-danger"}`}
      >
        {scan && `${scan.ok ? "✓" : "✕"} ${scan.message}`}
      </p>
      {(unreachable || error) && (
        <div
          role="alert"
          className="flex items-center gap-3 rounded-xl border border-line bg-ink px-3.5 py-3"
        >
          <div className="min-w-0 flex-1 break-words">
            {unreachable && (
              <p>
                원격 서버에 연결할 수 없거나 API 토큰이 필요합니다 — 서버 · 노드에서 토큰을
                입력하고 연결 테스트를 실행하세요
              </p>
            )}
            {error && (
              <p className={`selectable text-danger ${unreachable ? "mt-1 text-xs" : ""}`}>
                프로바이더 상태를 불러오지 못했습니다: {error}
              </p>
            )}
          </div>
          {unreachable && (
            <button type="button" onClick={onShowNodes} className={ALERT_BUTTON}>
              서버 · 노드
            </button>
          )}
          {error && (
            <button type="button" onClick={() => void load()} className={ALERT_BUTTON}>
              다시 시도
            </button>
          )}
        </div>
      )}
      {providers
        ? group(providers).map(({ family, providers: list }) => (
            <FamilyCard
              key={family.name}
              nodeId={node.id}
              family={family}
              providers={list}
              scanning={scanning}
              onRescan={discover}
              onSaved={onSaved}
            />
          ))
        : online &&
          !error && (
            <div role="status" aria-label="불러오는 중" className="space-y-3">
              {FAMILIES.map((f) => (
                <div key={f.name} className="h-28 animate-pulse rounded-xl border border-line bg-ink" />
              ))}
            </div>
          )}
      {!providers && !online && (
        <p className="text-muted">Main Host에 연결되면 AI 프로바이더가 여기에 표시됩니다.</p>
      )}
    </div>
  );
}

interface FormContext {
  nodeId: string;
  /** The server is being searched for CLIs. */
  scanning: boolean;
  onRescan: () => Promise<void>;
  onSaved: () => Promise<void>;
}

interface FamilyProps extends FormContext {
  family: Family;
  providers: ProviderStatus[];
}

function FamilyCard({ family, providers, ...context }: FamilyProps) {
  const [chosen, setChosen] = useState(
    () =>
      (
        providers.find((p) => p.configured) ??
        providers.find((p) => p.detected_binary) ??
        providers[0]!
      ).provider,
  );
  const radios = useId();
  return (
    <section aria-label={family.name} className="rounded-xl border border-line bg-ink p-3.5">
      <header className="mb-3 flex items-center gap-2">
        <span className="size-2.5 shrink-0 rounded-full" style={{ background: family.color }} />
        <h3 className="text-sm font-semibold">{family.name}</h3>
        {providers.length > 1 && (
          <div
            role="radiogroup"
            aria-label={`${family.name} 연결 방식`}
            className="ml-1 flex rounded-md border border-line p-0.5"
          >
            {providers.map((p) => (
              <label
                key={p.provider}
                className="cursor-pointer rounded-sm px-2 text-xs leading-5 text-muted hover:text-text has-checked:bg-line has-checked:text-text has-focus-visible:outline-2 has-focus-visible:outline-shell"
              >
                <input
                  type="radio"
                  name={radios}
                  className="sr-only"
                  checked={chosen === p.provider}
                  onChange={() => setChosen(p.provider)}
                />
                {LOCAL_NAMES[p.provider] ?? p.backend_type.toUpperCase()}
              </label>
            ))}
          </div>
        )}
      </header>
      {/* All stay mounted, so switching never drops something half typed. */}
      {providers.map((p) => (
        <div key={p.provider} hidden={p.provider !== chosen}>
          <ProviderForm status={p} {...context} />
        </div>
      ))}
    </section>
  );
}

interface FormProps extends FormContext {
  status: ProviderStatus;
}

function ProviderForm({ status, nodeId, scanning, onRescan, onSaved }: FormProps) {
  const { provider, backend_type: backend } = status;
  // Undefined until edited, so fields follow what the server has stored.
  const [key, setKey] = useState("");
  const [baseUrl, setBaseUrl] = useState<string>();
  const [cliPath, setCliPath] = useState<string>();
  const [model, setModel] = useState<string>();
  const [working, setWorking] = useState<"save" | "clear" | "test">();
  const [result, setResult] = useState<ProviderTest>();

  const changes: ProviderUpdate = {
    ...(key.trim() && { api_key: key.trim() }),
    ...changed("base_url", baseUrl, status.base_url),
    ...changed("cli_path", cliPath, status.cli_path),
    ...changed("default_model", model, status.default_model),
  };
  const dirty = Object.keys(changes).length > 0;

  const store = async (update: ProviderUpdate) => {
    await api.saveProvider(nodeId, provider, update);
    await onSaved();
    setKey("");
    setBaseUrl(undefined);
    setCliPath(undefined);
    setModel(undefined);
  };
  const run = async (what: NonNullable<typeof working>, job: () => Promise<ProviderTest>) => {
    setWorking(what);
    setResult(undefined);
    try {
      setResult(await job());
    } catch (e) {
      setResult({ ok: false, message: (e as Error).message });
    } finally {
      setWorking(undefined);
    }
  };
  const save = () =>
    run("save", async () => {
      await store(changes);
      return { ok: true, message: "저장했습니다." };
    });
  const clearKey = () =>
    run("clear", async () => {
      await api.saveProvider(nodeId, provider, { clear_api_key: true });
      await onSaved();
      return { ok: true, message: "API 키를 삭제했습니다." };
    });
  // The server tests what it has stored, so edits are saved first.
  const test = () =>
    run("test", async () => {
      if (dirty) await store(changes);
      return api.testProvider(nodeId, provider);
    });

  return (
    <form
      onSubmit={(e: FormEvent) => {
        e.preventDefault();
        if (dirty && !working) void save();
      }}
    >
      <div className="grid grid-cols-[3fr_2fr] gap-3">
        {backend === "api" && (
          <Field
            label="API 키"
            action={
              status.has_api_key && (
                <button
                  type="button"
                  disabled={Boolean(working)}
                  onClick={() => void clearKey()}
                  className="text-xs text-muted hover:text-danger disabled:opacity-40"
                >
                  키 삭제
                </button>
              )
            }
          >
            {(id) => (
              <input
                id={id}
                type="password"
                autoComplete="off"
                value={key}
                onChange={(e) => setKey(e.target.value)}
                placeholder={
                  status.has_api_key ? (status.api_key_masked ?? "••••••••") : "API 키를 붙여 넣으세요"
                }
                className={FIELD}
              />
            )}
          </Field>
        )}
        {backend === "cli" && (
          <CliLocation
            status={status}
            draft={cliPath}
            onChange={setCliPath}
            scanning={scanning}
            onRescan={onRescan}
          />
        )}
        {backend === "local" && (
          <Field label="Base URL">
            {(id) => (
              <TextInput
                id={id}
                value={baseUrl ?? status.base_url ?? ""}
                onChange={setBaseUrl}
                placeholder={BASE_URLS[provider] ?? "http://localhost:8080"}
              />
            )}
          </Field>
        )}
        <Field label="기본 모델">
          {(id) => (
            <TextInput
              id={id}
              value={model ?? status.default_model ?? ""}
              onChange={setModel}
              placeholder="프로바이더 기본값"
            />
          )}
        </Field>
      </div>
      <div className="mt-3 flex items-center gap-2">
        <StatusPill status={status} />
        <p
          role="status"
          title={result?.message}
          className={`selectable line-clamp-2 min-w-0 flex-1 text-xs break-words ${result?.ok ? "text-shell" : "text-danger"}`}
        >
          {result && `${result.ok ? "✓" : "✕"} ${result.message}`}
          {result?.latency_ms != null && (
            <span className="text-muted tabular-nums"> · {Math.round(result.latency_ms)}ms</span>
          )}
        </p>
        <button
          type="button"
          disabled={Boolean(working)}
          onClick={() => void test()}
          title={dirty ? "변경한 내용을 저장한 뒤 테스트합니다" : undefined}
          className="shrink-0 rounded-md border border-line px-3 py-1 hover:bg-line disabled:opacity-40"
        >
          {working === "test" ? "테스트 중…" : dirty ? "저장 후 테스트" : "연결 테스트"}
        </button>
        <button
          type="submit"
          disabled={!dirty || Boolean(working)}
          className="shrink-0 rounded-md bg-shell-deep px-3.5 py-1 font-semibold disabled:opacity-40"
        >
          {working === "save" ? "저장 중…" : "저장"}
        </button>
      </div>
    </form>
  );
}

interface CliLocationProps {
  status: ProviderStatus;
  /** Undefined until the path is edited. */
  draft?: string;
  onChange: (path: string) => void;
  scanning: boolean;
  onRescan: () => Promise<void>;
}

/** Shows where the CLI was found; typing a path is only a fallback. */
function CliLocation({ status, draft, onChange, scanning, onRescan }: CliLocationProps) {
  // Undefined until toggled, so a saved path keeps the input open.
  const [toggled, setToggled] = useState<boolean>();
  const inputId = useId();
  const open = toggled ?? Boolean(status.cli_path);
  const path = status.detected_binary ?? status.cli_path;

  return (
    <div className="min-w-0">
      <div className="mb-1 flex items-baseline justify-between gap-2">
        <span className="text-xs text-muted">CLI</span>
        <button
          type="button"
          aria-expanded={open}
          aria-controls={inputId}
          onClick={() => setToggled(!open)}
          className="text-xs text-muted underline-offset-2 hover:text-text hover:underline"
        >
          {open ? "수동 경로 접기" : "직접 경로 지정"}
        </button>
      </div>
      <div className="flex min-h-[34px] items-center gap-2 text-xs">
        <div role="status" className="flex min-w-0 flex-1 items-baseline gap-2">
          {path ? (
            <>
              <span className="shrink-0 text-shell">
                {status.detected_binary ? "자동 탐색됨" : "직접 지정됨"}
              </span>
              <span title={path} className="selectable truncate font-mono text-muted">
                {shortPath(path)}
              </span>
            </>
          ) : (
            <span className="text-muted">자동 탐색 안 됨 (설치 후 다시 탐색)</span>
          )}
        </div>
        <button
          type="button"
          disabled={scanning}
          onClick={() => void onRescan()}
          className="shrink-0 rounded-md border border-line px-2 py-0.5 hover:bg-line disabled:opacity-40"
        >
          {scanning ? "탐색 중…" : "다시 탐색"}
        </button>
      </div>
      <div id={inputId} hidden={!open} className="mt-1.5">
        <input
          aria-label="CLI 경로"
          value={draft ?? status.cli_path ?? ""}
          onChange={(e) => onChange(e.target.value)}
          placeholder="비워 두면 자동 탐색"
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          className={FIELD}
        />
      </div>
    </div>
  );
}

/** Abbreviates the home directory, as a shell would. */
function shortPath(path: string) {
  return path.replace(/^(\/Users\/[^/]+|\/home\/[^/]+|[A-Z]:\\Users\\[^\\]+)(?=[\\/])/i, "~");
}

function changed(name: keyof ProviderUpdate, draft: string | undefined, stored?: string | null) {
  return draft !== undefined && draft.trim() !== (stored ?? "") ? { [name]: draft.trim() } : {};
}

function StatusPill({ status }: { status: ProviderStatus }) {
  const detected = status.backend_type === "cli" && !status.cli_path && status.detected_binary;
  const ready = status.configured || detected;
  return (
    <span
      className={`shrink-0 rounded-full border px-2 text-[11px] leading-5 ${ready ? "border-shell/40 text-shell" : "border-line text-muted"}`}
    >
      {detected ? "CLI 감지됨" : ready ? "연결됨" : "미설정"}
    </span>
  );
}

interface TextInputProps {
  id: string;
  value: string;
  placeholder: string;
  onChange: (value: string) => void;
}

function TextInput({ id, value, placeholder, onChange }: TextInputProps) {
  return (
    <input
      id={id}
      value={value}
      onChange={(e) => onChange(e.target.value)}
      placeholder={placeholder}
      spellCheck={false}
      autoCapitalize="off"
      autoCorrect="off"
      className={FIELD}
    />
  );
}

interface FieldProps {
  label: string;
  action?: ReactNode;
  children: (id: string) => ReactNode;
}

function Field({ label, action, children }: FieldProps) {
  const id = useId();
  return (
    <div>
      <div className="mb-1 flex items-baseline justify-between">
        <label htmlFor={id} className="text-xs text-muted">
          {label}
        </label>
        {action}
      </div>
      {children(id)}
    </div>
  );
}
