import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer, type ViteDevServer } from "vite";
import type { Attachment, ProviderQuota } from "../src/types.ts";

let vite: ViteDevServer;
before(async () => {
  // Preferences are applied to the page as soon as they are loaded.
  Object.assign(globalThis, { document: { documentElement: { dataset: {}, style: {} }, body: { style: {} } } });
  vite = await createServer({
    server: { middlewareMode: true, ws: false, watch: null },
    appType: "custom",
    logLevel: "error",
    optimizeDeps: { noDiscovery: true },
  });
});
after(() => vite.close());

const render = async (module: string, name: string, props: object) =>
  renderToStaticMarkup(createElement((await vite.ssrLoadModule(module))[name], props));
const logosOf = (html: string) => [...html.matchAll(/data-provider="(\w+)"/g)].map((m) => m[1]);
const textOf = (html: string) => html.replace(/<[^>]+>/g, "");

const quota = (provider: string, name: string, remaining: number): ProviderQuota => ({
  provider,
  name,
  status: "live",
  buckets: [{ id: "5h", label: "5시간", window: "5h", used_percent: 100 - remaining, remaining_percent: remaining }],
});

test("the status bar shows quotas only, without tokens or cost", async () => {
  const summary = (providers: ProviderQuota[], mode = "remaining") =>
    render("/src/components/StatusBar.tsx", "QuotaSummary", { providers, mode });
  const claude = quota("claude", "Claude", 42);
  claude.buckets.push({ id: "w", label: "주간", window: "weekly", used_percent: 90, remaining_percent: 10 });
  const providers = [quota("antigravity", "Antigravity", 27), claude];
  for (const [mode, text, titles] of [
    ["remaining", "27%5h42%5h·10%주간", ["Antigravity (남은량): 5시간 27% 남음", "Claude (남은량): 5시간 42% 남음 · 주간 10% 남음"]],
    ["used", "73%5h58%5h·90%주간", ["Antigravity (사용량): 5시간 73% 사용", "Claude (사용량): 5시간 58% 사용 · 주간 90% 사용"]],
  ] as const) {
    const html = await summary(providers, mode);
    assert.equal(textOf(html), text);
    assert.deepEqual(logosOf(html), ["antigravity", "claude"]);
    for (const title of titles) assert.ok(html.includes(`aria-label="${title}"`) && html.includes(`title="${title}"`));
    assert.match(html, /text-red-300/);
  }
  assert.equal(textOf(await summary([])), "사용량");
});

test("a sent message shows its mentions as pills of text", async () => {
  const image = (id: string): Attachment => ({ id, name: `${id}.png`, mime_type: "image/png", size_bytes: 1, path: "" });
  const files = [image("a"), { ...image("b"), mime_type: "text/plain" }, image("c")];
  const html = await render("/src/components/Chat.tsx", "UserText", {
    content: "[Image #1] 을 [이미지 #2] 처럼 [Image #3]",
    files,
    onOpen: () => {},
  });
  assert.equal(textOf(html), "이미지 #1 을 이미지 #2 처럼 [Image #3]");
  assert.deepEqual([...html.matchAll(/title="(\w\.png)/g)].map((m) => m[1]), ["a.png", "c.png"]);
  assert.ok(!html.includes("<svg"));
});

test("the logo follows the provider, then the id of the profile, then its name", async () => {
  const { resolveProvider } = await vite.ssrLoadModule("/src/components/ProviderLogo.tsx");
  const kinds = (key: string, values: string[]) => values.map((v) => resolveProvider({ [key]: v }));
  assert.deepEqual(
    kinds("provider", ["claude-cli", "anthropic", "agy-cli", "codex-cli", "openai", "opencode-cli", "ollama", "google"]),
    ["claude", "claude", "antigravity", "codex", "codex", "opencode", "local", "unknown"],
  );
  assert.deepEqual(
    kinds("id", ["claude", "nas:antigravity", "agy", "my-codex", "opencode", "local-llm", "claude-box:codex", "a1b2"]),
    ["claude", "antigravity", "antigravity", "codex", "opencode", "local", "codex", "unknown"],
  );
  assert.equal(resolveProvider({ id: "a1b2", name: "Claude 리뷰어" }), "claude");
  assert.equal(resolveProvider({ provider: "codex-cli", id: "claude", name: "Claude" }), "codex");
  assert.equal(resolveProvider({ provider: "", id: "codex" }), "codex");
  assert.equal(resolveProvider({}), "unknown");
});

test("a worker starts with the logo of its AI and keeps the name", async () => {
  const row = (status: string) =>
    render("/src/components/WorkerProgressCard.tsx", "WorkerRow", {
      worker: { id: "w", title: "로그인 수정", status, node_id: "n", ai_profile_id: "nas:codex", started_at: "" },
      profileName: "Codex",
      now: 0,
      onCancel: async () => {},
    });
  const running = await row("running");
  assert.deepEqual(logosOf(running), ["codex"]);
  assert.ok(running.indexOf("<svg") < running.indexOf("로그인 수정"));
  assert.match(textOf(running), /로그인 수정Codex/);
  assert.match(running, /animate-pulse bg-emerald-400/);
  assert.match(await row("failed"), /bg-red-400/);
  const done = await row("done");
  assert.ok(done.includes("bg-emerald-400") && !done.includes("animate-pulse"));
});
