import { useCallback, useEffect, useId, useRef, useState, type FormEvent } from "react";
import { api } from "../api";
import type { System } from "../systems";
import type { AiProfile, PersonaUpdate } from "../types";
import { Badge, RoleBadge } from "./Badge";
import { Block, BUTTON, Card, Empty, FIELD, Labeled, LoadError, Row, Segmented } from "./SettingsParts";

const ROLES = ["총괄 지휘", "홈서버 집사", "코드 구현", "코드 리뷰", "리서치", "문서 정리"];
/** What the editor of an AI changes. The memory is the server's, edited on its own. */
const KEYS = ["role_title", "role_description", "soul_md", "permission_mode"] as const;
const PERMISSIONS = [
  ["", "기본"],
  ["safe", "승인 요청"],
  ["accept_edits", "편집 허용"],
  ["auto_approve", "전체 액세스"],
] as const;

const count = new Intl.NumberFormat("ko");
/** A memory is sent whole on every turn, so the server keeps it small. */
const MAX_MEMORY = 8 * 1024;
const bytes = (text: string) => new TextEncoder().encode(text).length;
const SAVE_KEYS = /Mac/.test(navigator.userAgent) ? "⌘S" : "Ctrl+S";

/** Only the fields that differ from what the server has stored. */
type Draft = Partial<PersonaUpdate>;

/** Unsaved text by AI. Outlives the settings, which Escape closes. */
let kept: Record<string, Draft> = {};
/** Unsaved server memories by server, likewise. */
let keptMemory: Record<string, string> = {};

/** What the server has for an AI, and why the last request for it failed. */
interface Loaded {
  stored?: PersonaUpdate;
  error?: string;
}

interface Props {
  systems: System[];
  /** AI to start with; the main AI of the Main Host when omitted. */
  initialId?: string;
  online: boolean;
  /** The section is showing. */
  active: boolean;
  /** Reloads servers and AIs. */
  onRefresh: () => Promise<void>;
}

const aisOf = ({ sun, planets }: System) => (sun ? [sun, ...planets] : planets);

export function PersonaSettings({ systems, initialId, online, active, onRefresh }: Props) {
  const [serverId, setServerId] = useState<string>();
  /** The AI last chosen on each server. */
  const [chosen, setChosen] = useState<Record<string, string>>({});
  const [drafts, setDrafts] = useState(kept);
  const [loaded, setLoaded] = useState<Record<string, Loaded>>({});
  /** Counts requests and saves by AI; an answer that was overtaken is dropped. */
  const turns = useRef<Record<string, number>>({});

  const setDraft = useCallback((profileId: string, draft: Draft) => {
    const { [profileId]: _, ...others } = kept;
    kept = Object.keys(draft).length > 0 ? { ...others, [profileId]: draft } : others;
    setDrafts(kept);
  }, []);

  const load = useCallback((profileId: string) => {
    const turn = (turns.current[profileId] ?? 0) + 1;
    turns.current[profileId] = turn;
    const finish = (result: Loaded) => {
      if (turns.current[profileId] !== turn) return;
      setLoaded((all) => ({ ...all, [profileId]: { ...all[profileId], error: undefined, ...result } }));
    };
    api.getPersona(profileId).then(
      (persona) => finish({ stored: toFields(persona) }),
      (e: Error) => finish({ error: e.message }),
    );
  }, []);

  const system =
    systems.find((s) => s.node.id === serverId) ??
    systems.find((s) => aisOf(s).some((p) => p.id === initialId)) ??
    systems.find((s) => s.node.is_main_host) ??
    systems[0];
  const ais = system ? aisOf(system) : [];
  const ids = JSON.stringify(ais.map((p) => p.id));

  // Again on every visit: the AIs may have added to their own memory.
  useEffect(() => {
    if (active && online) (JSON.parse(ids) as string[]).forEach(load);
  }, [active, online, ids, load]);

  if (!system) {
    return (
      <p className="text-muted">
        {online ? "등록된 AI가 없습니다." : "Main Host에 연결되면 AI가 여기에 표시됩니다."}
      </p>
    );
  }
  const { node } = system;
  const profile = ais.find((p) => p.id === chosen[node.id]) ?? ais.find((p) => p.id === initialId) ?? ais[0];

  const saved = (profileId: string, sent: PersonaUpdate, stored: PersonaUpdate) => {
    turns.current[profileId] = (turns.current[profileId] ?? 0) + 1;
    setLoaded((all) => ({ ...all, [profileId]: { ...all[profileId], error: undefined, stored } }));
    // Whatever was typed while saving is still to be saved.
    const now = { ...loaded[profileId]?.stored, ...kept[profileId] };
    setDraft(
      profileId,
      Object.fromEntries(
        KEYS.filter((key) => now[key] !== undefined && now[key] !== sent[key] && now[key] !== stored[key]).map(
          (key) => [key, now[key]],
        ),
      ),
    );
  };

  return (
    <>
      <div className="space-y-3">
        <ServerTabs
          systems={systems}
          selectedId={node.id}
          online={online}
          drafts={drafts}
          onSelect={setServerId}
        />
        {system.sun && (
          <ServerMemory
            key={node.id}
            nodeId={node.id}
            nodeName={node.name}
            sun={system.sun}
            loaded={loaded[system.sun.id]}
            online={online}
            onRetry={() => system.sun && load(system.sun.id)}
            onSaved={(profileId, memory) =>
              setLoaded((all) => {
                const stored = all[profileId]?.stored;
                return stored ? { ...all, [profileId]: { ...all[profileId], stored: { ...stored, memory_md: memory } } } : all;
              })
            }
          />
        )}
        {profile ? (
          <AiCards
            ais={ais}
            sunId={system.sun?.id}
            selectedId={profile.id}
            loaded={loaded}
            drafts={drafts}
            onSelect={(id) => setChosen((all) => ({ ...all, [node.id]: id }))}
          />
        ) : (
          <div className="rounded-xl border border-dashed border-line">
            <Empty>이 서버에서 실행하는 AI가 없습니다.</Empty>
          </div>
        )}
      </div>
      {profile && (
        <Editor
          key={profile.id}
          profile={profile}
          loaded={loaded[profile.id]}
          draft={drafts[profile.id]}
          online={online}
          active={active}
          onDraft={setDraft}
          onRetry={() => load(profile.id)}
          onSaved={saved}
          onRefresh={onRefresh}
        />
      )}
    </>
  );
}

const Unsaved = () => (
  <span role="img" aria-label="저장 안 됨" title="저장 안 됨" className="size-1.5 shrink-0 rounded-full bg-emerald-400" />
);

interface ServerTabsProps {
  systems: System[];
  selectedId: string;
  online: boolean;
  drafts: Record<string, Draft>;
  onSelect: (nodeId: string) => void;
}

function ServerTabs({ systems, selectedId, online, drafts, onSelect }: ServerTabsProps) {
  const name = useId();
  return (
    <div role="radiogroup" aria-label="서버 선택" className="flex flex-wrap gap-x-1 border-b border-line">
      {systems.map((system) => {
        const { node } = system;
        const ais = aisOf(system);
        const up = online && node.mode !== "offline";
        return (
          <label
            key={node.id}
            className="relative -mb-px flex max-w-full cursor-pointer items-center gap-2 rounded-t-md border-b-2 border-transparent px-3 py-2 text-xs text-muted hover:text-text has-checked:border-shell has-checked:text-text has-focus-visible:outline-2 has-focus-visible:-outline-offset-2 has-focus-visible:outline-shell"
          >
            <input
              type="radio"
              name={name}
              className="sr-only"
              checked={node.id === selectedId}
              onChange={() => onSelect(node.id)}
            />
            <span
              role="img"
              aria-label={up ? "온라인" : "오프라인"}
              title={up ? "온라인" : "오프라인"}
              className={`size-1.5 shrink-0 rounded-full ${up ? "bg-shell" : "bg-muted/50"}`}
            />
            <span className="truncate font-medium">{node.name}</span>
            <span className="shrink-0 text-muted tabular-nums">({ais.length})</span>
            {ais.some((p) => drafts[p.id]) && <Unsaved />}
          </label>
        );
      })}
    </div>
  );
}

interface AiCardsProps {
  ais: AiProfile[];
  sunId?: string;
  selectedId: string;
  loaded: Record<string, Loaded>;
  drafts: Record<string, Draft>;
  onSelect: (profileId: string) => void;
}

function AiCards({ ais, sunId, selectedId, loaded, drafts, onSelect }: AiCardsProps) {
  const name = useId();
  return (
    <div
      role="radiogroup"
      aria-label="AI 선택"
      className="grid grid-cols-[repeat(auto-fill,minmax(180px,1fr))] gap-2"
    >
      {ais.map((p) => {
        const stored = loaded[p.id]?.stored;
        const role = stored?.role_title ?? p.role_title;
        const written = [["SOUL", "SOUL.md", stored?.soul_md]].filter(([, , text]) => text?.trim());
        return (
          <label
            key={p.id}
            className="relative min-w-0 cursor-pointer rounded-xl border border-line bg-ink px-3 py-2.5 transition-colors hover:bg-raised has-checked:border-shell/70 has-checked:bg-raised has-focus-visible:outline-2 has-focus-visible:outline-shell"
          >
            <input
              type="radio"
              name={name}
              className="sr-only"
              checked={p.id === selectedId}
              onChange={() => onSelect(p.id)}
            />
            <span className="flex items-center gap-2">
              <span className="size-2 shrink-0 rounded-full" style={{ background: p.color }} aria-hidden />
              <span className="truncate font-medium" title={p.name}>
                {p.name}
              </span>
              <Badge backend={p.backend_type} color={p.color} />
              {p.id === sunId && (
                <span title="이 서버의 태양 AI" className="shrink-0 text-[11px] text-amber-300">
                  ☀ 태양
                </span>
              )}
              {drafts[p.id] && (
                <span className="ml-auto flex">
                  <Unsaved />
                </span>
              )}
            </span>
            <span className="mt-1.5 flex h-5 items-center gap-2 text-[11px] text-muted">
              {role ? <RoleBadge role={role} color={p.color} /> : "역할 없음"}
              <span className="ml-auto flex shrink-0 gap-1.5 font-mono text-[10px]">
                {written.map(([short, file]) => (
                  <span key={file} title={`${file} 작성됨`}>
                    {short}
                  </span>
                ))}
              </span>
            </span>
          </label>
        );
      })}
    </div>
  );
}

type EditorProps = Pick<Props, "online" | "active" | "onRefresh"> & {
  profile: AiProfile;
  loaded?: Loaded;
  draft?: Draft;
  onDraft: (profileId: string, draft: Draft) => void;
  onRetry: () => void;
  /** `sent` is what the form showed when it was saved. */
  onSaved: (profileId: string, sent: PersonaUpdate, stored: PersonaUpdate) => void;
};

function Editor({ profile, loaded = {}, draft = {}, online, active, onDraft, onRetry, onSaved, onRefresh }: EditorProps) {
  const { stored, error: loadError } = loaded;
  const [saving, setSaving] = useState(false);
  const [result, setResult] = useState<{ ok: boolean; message: string }>();

  const value = stored && { ...stored, ...draft };
  const changed = (key: keyof PersonaUpdate) => value?.[key] !== stored?.[key];
  const dirty = KEYS.some(changed);

  const save = async () => {
    if (!value || !dirty || !online || saving) return;
    const sent = { ...value, role_title: value.role_title.trim(), role_description: value.role_description.trim() };
    setSaving(true);
    setResult(undefined);
    try {
      // Never the memory, which may have been changed on its own meanwhile.
      const { memory_md: _, ...update } = sent;
      const answer = await api.savePersona(profile.id, update);
      onSaved(profile.id, value, toFields({ ...sent, ...answer }));
      // Saved by now, so a failed refresh must not look like a failed save.
      await onRefresh().catch(() => undefined);
      setResult({ ok: true, message: "저장했습니다." });
    } catch (e) {
      setResult({ ok: false, message: (e as Error).message });
    } finally {
      setSaving(false);
    }
  };

  useEffect(() => {
    if (!active) return;
    const onKey = (e: KeyboardEvent) => {
      // By its place on the keyboard too: Korean input turns the letter into ㄴ.
      const isS = e.code === "KeyS" || e.key.toLowerCase() === "s";
      if (!isS || !(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey) return;
      e.preventDefault();
      if (!e.repeat) void save();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  if (!stored || !value) {
    // Never an empty form: saving one would erase what is on the server.
    if (loadError) {
      return (
        <div className="rounded-xl border border-line bg-ink">
          <LoadError what={`${profile.name}의 역할과 지침을`} error={loadError} onRetry={onRetry} />
        </div>
      );
    }
    return online ? (
      <div role="status" aria-label="불러오는 중" className="space-y-7">
        {["h-56", "h-80"].map((height) => (
          <div key={height} className={`${height} animate-pulse rounded-xl border border-line bg-ink`} />
        ))}
      </div>
    ) : (
      <p className="text-muted">Main Host에 연결되면 역할과 지침이 여기에 표시됩니다.</p>
    );
  }

  const edit = (change: Draft) => {
    setResult(undefined);
    onDraft(profile.id, difference({ ...value, ...change }, stored));
  };
  const text = value.soul_md;

  return (
    <form
      aria-label={`${profile.name} 역할과 지침`}
      className="space-y-7"
      onSubmit={(e: FormEvent) => {
        e.preventDefault();
        void save();
      }}
    >
      <Card title="역할 & 실행 권한" keywords="역할 명칭 설명 실행 권한 모드 안전 모드 자동 승인">
        <Block>
          <Labeled label="역할 명칭">
            {(id) => (
              <input
                id={id}
                value={value.role_title}
                onChange={(e) => edit({ role_title: e.target.value })}
                placeholder="예: 총괄 지휘"
                maxLength={40}
                className={FIELD}
              />
            )}
          </Labeled>
          <div role="group" aria-label="추천 역할" className="mt-2 flex flex-wrap gap-1.5">
            {ROLES.map((role) => (
              <button
                key={role}
                type="button"
                aria-pressed={value.role_title === role}
                onClick={() => edit({ role_title: role })}
                className="rounded-full border border-line px-2.5 text-[11px] leading-5 text-muted hover:text-text aria-pressed:border-shell aria-pressed:text-shell"
              >
                {role}
              </button>
            ))}
          </div>
        </Block>
        <Block>
          <Labeled label="역할 설명">
            {(id) => (
              <input
                id={id}
                value={value.role_description}
                onChange={(e) => edit({ role_description: e.target.value })}
                placeholder="이 AI가 맡는 일을 한 줄로 적으세요"
                className={FIELD}
              />
            )}
          </Labeled>
        </Block>
        <Row
          title="실행 권한 모드"
          hint="기본은 서버 설정을 따릅니다. 자동 승인은 확인 없이 도구를 바로 실행합니다."
        >
          <Segmented<string>
            label="실행 권한 모드"
            value={value.permission_mode ?? ""}
            options={PERMISSIONS}
            onChange={(mode) => edit({ permission_mode: mode })}
          />
        </Row>
      </Card>
      <Card
        title="지침 (SOUL.md)"
        hint="이 AI의 말투, 판단 기준, 꼭 지켜야 할 규칙입니다."
        keywords="SOUL.md 페르소나 지침"
        action={
          <span className="shrink-0 text-xs text-muted tabular-nums">
            {count.format([...text].length)}자 · {count.format(text ? text.split("\n").length : 0)}줄
          </span>
        }
      >
        <textarea
          aria-label="SOUL.md (페르소나 · 지침)"
          rows={16}
          value={text}
          onChange={(e) => edit({ soul_md: e.target.value })}
          placeholder="말투, 판단 기준, 꼭 지켜야 할 규칙"
          spellCheck={false}
          className="block w-full resize-y rounded-xl bg-transparent px-4 py-3 font-mono text-xs leading-5 placeholder:font-sans placeholder:text-muted"
        />
      </Card>
      <div className="sticky bottom-0 z-10 flex items-center gap-2 border-t border-line bg-panel py-3">
        <p
          role="status"
          className={`selectable line-clamp-2 min-w-0 flex-1 text-xs break-words ${
            result ? (result.ok ? "text-shell" : "text-danger") : dirty ? "text-emerald-300" : "text-muted"
          }`}
        >
          {result && (!result.ok || !dirty)
            ? `${result.ok ? "✓" : "✕"} ${result.message}`
            : dirty
              ? "● 변경 사항 있음"
              : loadError && `최신 내용을 불러오지 못했습니다: ${loadError}`}
        </p>
        {dirty && (
          <button type="button" disabled={saving} onClick={() => edit(stored)} className={BUTTON}>
            되돌리기
          </button>
        )}
        <button
          type="submit"
          title={`저장 (${SAVE_KEYS})`}
          disabled={!dirty || !online || saving}
          className="shrink-0 rounded-md border border-line px-3.5 py-1 font-semibold text-muted enabled:border-emerald-500 enabled:bg-emerald-600 enabled:text-white enabled:hover:bg-emerald-500"
        >
          {saving ? "저장 중…" : "저장"}
        </button>
      </div>
    </form>
  );
}

interface ServerMemoryProps {
  nodeId: string;
  nodeName: string;
  /** Its main AI, which reads and writes the memory. */
  sun: AiProfile;
  loaded?: Loaded;
  online: boolean;
  onRetry: () => void;
  onSaved: (profileId: string, memory: string) => void;
}

/**
 * The memory of kame-shell on a server: what its main AI ("sun") keeps across
 * conversations. It stays with the server when another AI becomes the sun.
 */
function ServerMemory({ nodeId, nodeName, sun, loaded = {}, online, onRetry, onSaved }: ServerMemoryProps) {
  const stored = loaded.stored?.memory_md;
  const [draft, setDraftState] = useState<string | undefined>(keptMemory[nodeId]);
  const [saving, setSaving] = useState(false);
  const [result, setResult] = useState<{ ok: boolean; message: string }>();
  const setDraft = (text: string | undefined) => {
    const { [nodeId]: _, ...others } = keptMemory;
    keptMemory = text === undefined ? others : { ...others, [nodeId]: text };
    setDraftState(text);
  };
  const value = draft ?? stored ?? "";
  const dirty = stored !== undefined && draft !== undefined && draft !== stored;
  const size = bytes(value);

  const save = async () => {
    if (!dirty || !online || saving || size > MAX_MEMORY) return;
    setSaving(true);
    setResult(undefined);
    try {
      const answer = await api.savePersona(sun.id, { memory_md: value });
      onSaved(sun.id, answer?.memory_md ?? value);
      setDraft(undefined);
      setResult({ ok: true, message: "저장했습니다." });
    } catch (e) {
      setResult({ ok: false, message: (e as Error).message });
    } finally {
      setSaving(false);
    }
  };

  return (
    <Card
      title={`☀ 서버 메모리 · ${nodeName}`}
      hint={`kame-shell이 이 서버에서 기억하는 내용입니다. 태양 AI(${sun.name})가 읽고 쓰며, 태양을 바꿔도 메모리는 서버에 남습니다.`}
      keywords="MEMORY.md 서버 메모리 태양 장기 기억"
      action={
        <span className={`shrink-0 text-xs tabular-nums ${size > MAX_MEMORY ? "text-danger" : "text-muted"}`}>
          {count.format(size)} / {count.format(MAX_MEMORY)}바이트
        </span>
      }
    >
      {stored === undefined ? (
        loaded.error ? (
          <LoadError what="서버 메모리를" error={loaded.error} onRetry={onRetry} />
        ) : (
          <div role="status" aria-label="불러오는 중" className="h-40 animate-pulse rounded-xl bg-ink" />
        )
      ) : (
        <>
          <textarea
            aria-label={`${nodeName} 서버 메모리`}
            rows={10}
            value={value}
            onChange={(e) => {
              setResult(undefined);
              setDraft(e.target.value === stored ? undefined : e.target.value);
            }}
            placeholder="대화가 바뀌어도 기억해야 할 사실"
            spellCheck={false}
            className="block w-full resize-y bg-transparent px-4 py-3 font-mono text-xs leading-5 placeholder:font-sans placeholder:text-muted"
          />
          <div className="flex items-center gap-2 border-t border-line px-3 py-2">
            <p
              role="status"
              className={`min-w-0 flex-1 text-xs ${
                result ? (result.ok ? "text-shell" : "text-danger") : size > MAX_MEMORY ? "text-danger" : "text-muted"
              }`}
            >
              {result
                ? `${result.ok ? "✓" : "✕"} ${result.message}`
                : size > MAX_MEMORY
                  ? "한도를 넘어 저장할 수 없습니다. 줄여 주세요."
                  : dirty
                    ? "● 변경 사항 있음"
                    : ""}
            </p>
            {dirty && (
              <button type="button" disabled={saving} onClick={() => setDraft(undefined)} className={BUTTON}>
                되돌리기
              </button>
            )}
            <button
              type="button"
              disabled={!dirty || !online || saving || size > MAX_MEMORY}
              onClick={() => void save()}
              className="shrink-0 rounded-md border border-line px-3.5 py-1 text-xs font-semibold text-muted enabled:border-emerald-500 enabled:bg-emerald-600 enabled:text-white enabled:hover:bg-emerald-500"
            >
              {saving ? "저장 중…" : "메모리 저장"}
            </button>
          </div>
        </>
      )}
    </Card>
  );
}

/** An AI without a persona may come with fields missing or null. */
function toFields(persona: { [K in keyof PersonaUpdate]?: string | null }): PersonaUpdate {
  return {
    role_title: persona.role_title ?? "",
    role_description: persona.role_description ?? "",
    soul_md: persona.soul_md ?? "",
    memory_md: persona.memory_md ?? "",
    permission_mode: persona.permission_mode ?? "",
  };
}

function difference(value: PersonaUpdate, stored: PersonaUpdate): Draft {
  return Object.fromEntries(
    KEYS.filter((key) => value[key] !== stored[key]).map((key) => [key, value[key]]),
  );
}
