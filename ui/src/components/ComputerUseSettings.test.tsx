import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { api } from "../api";
import type { AiProfile, Node, ProviderStatus, VoiceSettings } from "../types";
import { ComputerUseSettings } from "./ComputerUseSettings";

const hub: Node = {
  id: "hub", name: "서버", mode: "hub", os: "linux", is_main_host: false, accent_color: "",
  primary_ai_profile_id: "primary",
};
const desktop: Node = {
  id: "mac", name: "맥", mode: "connected", os: "macos", is_main_host: true, accent_color: "",
  primary_ai_profile_id: "regular",
};
const regular: AiProfile = {
  id: "regular", name: "작업용", provider: "codex-cli", backend_type: "cli",
  default_node_id: desktop.id, model: "", color: "",
};
const settings: VoiceSettings = {
  stt_backend: "browser", tts_backend: "browser", voice_mode: "off", auto_speak_reply: false, language: "ko",
};
const installed = (provider: string): ProviderStatus => ({
  provider, backend_type: "cli", configured: true, has_api_key: false,
});

let root: Root;
let box: HTMLElement;
beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  box = document.body.appendChild(document.createElement("div"));
  root = createRoot(box);
  vi.spyOn(api, "nodeVoiceSettings").mockResolvedValue(settings);
  vi.spyOn(api, "saveNodeVoiceSettings").mockImplementation(async (_, change) => change);
  vi.spyOn(api, "providers").mockResolvedValue([installed("codex-cli"), installed("claude-cli")]);
  vi.spyOn(api, "listProviderModels").mockResolvedValue({ models: ["model-a", "model-b"] });
});
afterEach(async () => {
  await act(async () => root.unmount());
  box.remove();
  vi.restoreAllMocks();
});

async function render(change: Partial<VoiceSettings> = {}, primary = "claude-cli") {
  let saved = { ...settings, ...change };
  vi.spyOn(api, "voiceSettings").mockResolvedValue(saved);
  vi.spyOn(api, "saveVoiceSettings").mockImplementation(async (update) => (saved = { ...saved, ...update }));
  const profiles = [regular, { ...regular, id: "primary", provider: primary, default_node_id: hub.id }];
  await act(async () => root.render(
    <ComputerUseSettings nodes={[desktop, hub]} profiles={profiles} online active onComputerUse={vi.fn()} />,
  ));
}

const field = (name: string) => box.querySelector<HTMLSelectElement>(`select[aria-label="컴퓨터 유즈 ${name}"]`)!;
const choose = (name: string, value: string) => act(async () => {
  const select = field(name);
  select.value = value;
  select.dispatchEvent(new Event("change", { bubbles: true }));
});
const effort = () => [...box.querySelectorAll<HTMLInputElement>('[aria-label="컴퓨터 유즈 추론 강도"] input')];

test.each([undefined, "fast_cli"])("GUI auto (%s) follows the hub primary even on a headless hub", async (ai) => {
  await render({ live_computer_use_ai: ai });
  expect(field("실행 AI").value).toBe(ai ?? "");
  expect(field("실행 AI").selectedOptions[0]?.textContent).toContain("빠른 CLI 자동");
  expect(api.providers).toHaveBeenCalledWith("hub");
  expect(api.listProviderModels).toHaveBeenCalledExactlyOnceWith("hub", "claude-cli");
  expect(api.saveVoiceSettings).not.toHaveBeenCalled();
  expect(effort()[0]?.checked).toBe(true);
  expect(effort()[0]?.parentElement?.textContent).toBe("기본(낮음)");
});

test.each(["codex-cli", "claude-cli", "agy-cli"])("auto prefers the first installed CLI starting at %s", async (first) => {
  const order = ["codex-cli", "claude-cli", "agy-cli"];
  vi.mocked(api.providers).mockResolvedValue(order.map((provider, i) => ({
    ...installed(provider), configured: i >= order.indexOf(first),
  })).reverse());
  await render({ live_computer_use_ai: "fast_cli" }, "opencode-cli");
  expect(api.providers).toHaveBeenCalledWith("hub");
  expect(api.listProviderModels).toHaveBeenCalledExactlyOnceWith("hub", first);
});

test("auto skips an uninstalled primary", async () => {
  vi.mocked(api.providers).mockResolvedValue([installed("agy-cli")]);
  await render();
  expect(api.listProviderModels).toHaveBeenCalledExactlyOnceWith("hub", "agy-cli");
});

test.each([
  ["", "일반 채팅으로 실행합니다."],
  ["fast_cli", "빠른 실행을 시작할 수 없습니다."],
])("missing CLI hint for %s", async (ai, hint) => {
  vi.mocked(api.providers).mockResolvedValue([]);
  await render({ live_computer_use_ai: ai }, "opencode-cli");
  expect(box.textContent).toContain(hint);
});

test("auto can retry detection when no CLI was installed", async () => {
  vi.mocked(api.providers).mockResolvedValue([]);
  await render({}, "opencode-cli");
  expect(field("모델").disabled).toBe(true);
  expect(api.listProviderModels).not.toHaveBeenCalled();
  vi.mocked(api.providers).mockResolvedValue([installed("agy-cli")]);
  await act(async () => box.querySelector<HTMLButtonElement>('[aria-label="모델 목록 새로고침"]')!.click());
  expect(api.listProviderModels).toHaveBeenCalledWith("hub", "agy-cli");
  expect(field("모델").disabled).toBe(false);
});

test("late CLI detection cannot replace a newly selected profile's models", async () => {
  let finish!: (providers: ProviderStatus[]) => void;
  vi.mocked(api.providers).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
  await render({}, "opencode-cli");
  await choose("실행 AI", "regular");
  await act(async () => finish([installed("agy-cli")]));
  expect(api.listProviderModels).toHaveBeenCalledExactlyOnceWith("mac", "codex-cli");
  expect(field("모델").textContent).toContain("model-b");
});

test.each([
  ["fast_codex", "Codex", "codex-cli"],
  ["fast_claude", "Claude", "claude-cli"],
  ["fast_agy", "Antigravity", "agy-cli"],
])("%s loads and saves its model and effort without a matching profile", async (ai, name, provider) => {
  await render({ live_computer_use_ai: "regular", live_computer_use_model: "old" }, "opencode-cli");
  expect(api.listProviderModels).toHaveBeenCalledWith("mac", "codex-cli");
  expect(effort()[0]?.parentElement?.textContent).toBe("기본");
  expect(field("실행 AI").querySelector('[value="fast_cli"]')?.textContent).toBe("빠른 CLI 자동 (API 키 없음 · 추천)");
  await choose("실행 AI", ai);
  expect(api.saveVoiceSettings).toHaveBeenCalledWith({ live_computer_use_ai: ai, live_computer_use_model: "" });
  expect(field("실행 AI").selectedOptions[0]?.textContent).toBe(`${name} 빠른 실행 (API 키 없음)`);
  expect(api.listProviderModels).toHaveBeenLastCalledWith("hub", provider);
  expect(field("모델").value).toBe("");
  await choose("모델", "model-b");
  expect(api.saveVoiceSettings).toHaveBeenLastCalledWith({ live_computer_use_model: "model-b" });
  await act(async () => effort()[2]!.click());
  expect(api.saveVoiceSettings).toHaveBeenLastCalledWith({ live_computer_use_effort: "medium" });
  expect(effort()[2]?.checked).toBe(true);
});

test("Antigravity groups effort variants and keeps the saved model", async () => {
  vi.mocked(api.listProviderModels).mockResolvedValue({ models: ["gemini-low", "gemini-high"] });
  await render({ live_computer_use_ai: "fast_agy", live_computer_use_model: "gemini-high" });
  expect(field("모델").value).toBe("gemini");
  expect(field("모델").options).toHaveLength(2);
});

test("Gemini direct requires a key, offers static models and disables effort", async () => {
  await render({ live_computer_use_ai: "gemini_flash_direct" });
  expect(field("실행 AI").selectedOptions[0]?.textContent).toContain("API 키 필요");
  expect(api.listProviderModels).not.toHaveBeenCalled();
  expect(field("모델").textContent).toContain("gemini-3.5-flash-lite");
  expect(effort()[0]?.disabled).toBe(true);
});

test("a selected server uses its own primary and saves only to that server", async () => {
  await render();
  await choose("설정 서버", "mac");
  expect(api.listProviderModels).toHaveBeenLastCalledWith("mac", "codex-cli");
  await choose("실행 AI", "fast_agy");
  expect(api.saveNodeVoiceSettings).toHaveBeenCalledWith("mac", {
    live_computer_use_ai: "fast_agy", live_computer_use_model: "",
  });
  expect(api.listProviderModels).toHaveBeenLastCalledWith("mac", "agy-cli");
  expect(api.saveVoiceSettings).not.toHaveBeenCalled();
});
