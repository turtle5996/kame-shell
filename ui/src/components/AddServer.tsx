import { useId, useState, type FormEvent, type ReactNode } from "react";
import { OS_NAMES, type CreateNodeRequest, type Node } from "../types";

interface FormProps {
  online: boolean;
  onAdd: (request: CreateNodeRequest) => Promise<void>;
}

interface Props extends FormProps {
  onPair: (code: string) => Promise<Node>;
}

const SCHEME = "kame://pair?";
const COLORS = [
  ["#38bdf8", "하늘"],
  ["#34d399", "초록"],
  ["#f59e0b", "주황"],
  ["#a855f7", "보라"],
  ["#f472b6", "분홍"],
] as const;
const SYSTEMS: Node["os"][] = ["linux", "macos", "windows"];
const FIELD =
  "w-full rounded-lg border border-line bg-raised px-3 py-1.5 text-xs leading-5 placeholder:text-muted";

/** A pairing code says everything about a server; the form is for servers that cannot make one. */
export function AddServer({ online, onPair, onAdd }: Props) {
  const [code, setCode] = useState("");
  const [pairing, setPairing] = useState(false);
  const [error, setError] = useState("");
  const [added, setAdded] = useState("");
  const [open, setOpen] = useState(false);
  const id = useId();
  const ready = Boolean(code.trim()) && online && !pairing;

  const pair = async () => {
    setAdded("");
    if (!code.trim().startsWith(SCHEME)) {
      setError(`페어링 코드는 ${SCHEME} 로 시작합니다. 코드 전체를 붙여 넣으세요.`);
      return;
    }
    setPairing(true);
    setError("");
    try {
      const node = await onPair(code.trim());
      setCode("");
      setAdded(`${node.name} 연결됨`);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setPairing(false);
    }
  };

  return (
    <section aria-label="서버 추가" className="rounded-xl border border-line bg-ink p-4">
      <form
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          if (ready) void pair();
        }}
      >
        <label htmlFor={`${id}-code`} className="text-sm font-semibold">
          페어링 코드로 빠른 추가
        </label>
        <p id={`${id}-hint`} className="mt-0.5 mb-2.5 text-xs text-muted">
          추가할 컴퓨터의 kame-shell 설정에서 페어링 코드를 복사해 붙여 넣으세요.
        </p>
        <div className="flex items-center gap-2">
          <input
            id={`${id}-code`}
            value={code}
            onChange={(e) => {
              setCode(e.target.value);
              setError("");
            }}
            aria-describedby={`${id}-hint`}
            aria-invalid={error !== ""}
            placeholder={`${SCHEME}...`}
            autoComplete="off"
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            className={`${FIELD} min-w-0 flex-1 font-mono`}
          />
          <button
            type="submit"
            disabled={!ready}
            className="shrink-0 rounded-md bg-shell-deep px-4 py-1.5 font-semibold disabled:opacity-40"
          >
            {pairing ? "연결 중…" : "연결"}
          </button>
        </div>
      </form>
      <p role="status" className="mt-2 text-xs break-words text-shell empty:hidden">
        {added && `✓ ${added}`}
      </p>
      {error && (
        <p role="alert" className="selectable mt-2 text-xs break-words text-danger">
          ✕ {error}
        </p>
      )}
      <button
        type="button"
        aria-expanded={open}
        aria-controls={`${id}-manual`}
        onClick={() => setOpen(!open)}
        className="mt-3 text-xs text-muted underline-offset-2 hover:text-text hover:underline"
      >
        {open ? "직접 입력 접기" : "직접 입력으로 추가"}
      </button>
      <div id={`${id}-manual`} hidden={!open} className="mt-3 border-t border-line pt-3">
        <ServerForm
          online={online}
          onAdd={async (request) => {
            setError("");
            await onAdd(request);
            setAdded(`${request.name} 추가됨 · 아래에서 연결을 테스트하세요`);
            setOpen(false);
          }}
        />
      </div>
    </section>
  );
}

function ServerForm({ online, onAdd }: FormProps) {
  const [name, setName] = useState("");
  const [address, setAddress] = useState("");
  const [token, setToken] = useState("");
  const [os, setOs] = useState<Node["os"]>("linux");
  const [color, setColor] = useState<string>(COLORS[0][0]);
  // Undefined until chosen, so the default follows the OS.
  const [gui, setGui] = useState<boolean>();
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const id = useId();
  const hasGui = gui ?? os !== "linux";
  const ready = Boolean(name.trim() && address.trim()) && online && !saving;

  const submit = async () => {
    setSaving(true);
    setError("");
    try {
      await onAdd({
        name: name.trim(),
        address: address.trim(),
        os,
        accent_color: color,
        has_gui: hasGui,
        ...(token.trim() && { api_token: token.trim() }),
      });
      setName("");
      setAddress("");
      setToken("");
      setOs("linux");
      setColor(COLORS[0][0]);
      setGui(undefined);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setSaving(false);
    }
  };

  return (
    <form
      className="space-y-3"
      onSubmit={(e: FormEvent) => {
        e.preventDefault();
        if (ready) void submit();
      }}
    >
      <div className="grid grid-cols-[2fr_3fr] gap-3">
        <div>
          <label htmlFor={`${id}-name`} className="mb-1 block text-xs text-muted">
            서버 이름
          </label>
          <input
            id={`${id}-name`}
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="myserver"
            spellCheck={false}
            className={FIELD}
          />
        </div>
        <div>
          <label htmlFor={`${id}-address`} className="mb-1 block text-xs text-muted">
            주소
          </label>
          <input
            id={`${id}-address`}
            value={address}
            onChange={(e) => setAddress(e.target.value)}
            placeholder="http://myserver:7878 또는 Tailscale IP"
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            className={`${FIELD} font-mono placeholder:font-sans`}
          />
        </div>
      </div>
      <div>
        <label htmlFor={`${id}-token`} className="mb-1 block text-xs text-muted">
          API 토큰 (원격 서버 연동용)
        </label>
        <input
          id={`${id}-token`}
          type="password"
          autoComplete="off"
          value={token}
          onChange={(e) => setToken(e.target.value)}
          placeholder="선택 사항 · 원격 kame-core의 API 토큰"
          className={`${FIELD} font-mono placeholder:font-sans`}
        />
      </div>
      <div className="flex flex-wrap items-end gap-x-5 gap-y-3">
        <fieldset>
          <legend className="mb-1 text-xs text-muted">OS</legend>
          <div className="flex rounded-md border border-line p-0.5">
            {SYSTEMS.map((value) => (
              <Choice key={value} name={`${id}-os`} checked={os === value} onChoose={() => setOs(value)}>
                {OS_NAMES[value]}
              </Choice>
            ))}
          </div>
        </fieldset>
        <fieldset>
          <legend className="mb-1 text-xs text-muted">색상</legend>
          <div className="flex h-[26px] items-center gap-2">
            {COLORS.map(([value, label]) => (
              <label
                key={value}
                title={label}
                style={{ background: value }}
                className="size-5 cursor-pointer rounded-full ring-offset-2 ring-offset-ink has-checked:ring-2 has-checked:ring-text has-focus-visible:outline-2 has-focus-visible:outline-offset-4 has-focus-visible:outline-shell"
              >
                <input
                  type="radio"
                  name={`${id}-color`}
                  aria-label={label}
                  className="sr-only"
                  checked={color === value}
                  onChange={() => setColor(value)}
                />
              </label>
            ))}
          </div>
        </fieldset>
        <label className="flex h-[26px] cursor-pointer items-center gap-2 text-xs">
          <input
            type="checkbox"
            checked={hasGui}
            onChange={(e) => setGui(e.target.checked)}
            className="accent-shell"
          />
          GUI 노드
        </label>
        <button
          type="submit"
          disabled={!ready}
          className="ml-auto rounded-md bg-shell-deep px-3.5 py-1 font-semibold disabled:opacity-40"
        >
          {saving ? "추가 중…" : "추가"}
        </button>
      </div>
      {error && (
        <p role="alert" className="selectable text-xs break-words text-danger">
          {error}
        </p>
      )}
    </form>
  );
}

interface ChoiceProps {
  name: string;
  checked: boolean;
  onChoose: () => void;
  children: ReactNode;
}

function Choice({ name, checked, onChoose, children }: ChoiceProps) {
  return (
    <label className="cursor-pointer rounded-sm px-2 text-xs leading-5 text-muted hover:text-text has-checked:bg-line has-checked:text-text has-focus-visible:outline-2 has-focus-visible:outline-shell">
      <input type="radio" name={name} className="sr-only" checked={checked} onChange={onChoose} />
      {children}
    </label>
  );
}
