import assert from "node:assert/strict";
import { after, before, test } from "node:test";
import { createServer, type ViteDevServer } from "vite";

let vite: ViteDevServer;
before(async () => {
  vite = await createServer({
    server: { middlewareMode: true, ws: false, watch: null },
    appType: "custom",
    logLevel: "error",
    optimizeDeps: { noDiscovery: true },
  });
});
after(() => vite.close());

test("the hub canvas gives its pixels back while nobody sees it", async () => {
  const context = (): unknown =>
    new Proxy({}, { get: (_, key) => (key === "fillStyle" ? "#000000" : () => context()), set: () => true });
  const element = () => ({ width: 300, height: 150, getContext: context });
  let changed = () => {};
  const page = {
    hidden: false,
    createElement: element,
    addEventListener: (_: string, listener: () => void) => (changed = listener),
    removeEventListener: () => {},
  };
  Object.assign(globalThis, {
    document: page,
    window: { devicePixelRatio: 3 },
    requestAnimationFrame: () => 1,
    cancelAnimationFrame: () => {},
  });
  const { createGalaxy } = (await vite.ssrLoadModule(
    "/src/components/galaxy.ts",
  )) as typeof import("../src/components/galaxy.ts");
  const canvas = element();
  const size = () => [canvas.width, canvas.height];
  const galaxy = createGalaxy(canvas as unknown as HTMLCanvasElement, { onPlace: () => {}, onCamera: () => {} });
  const host = { id: "a", x: 50, y: 40, r: 10, color: "#ffffff", offline: false };
  const show = (width: number) => galaxy.setScene({ width, height: 80, servers: [host], serverId: null, system: null });

  show(100);
  assert.deepEqual(size(), [200, 160]);
  galaxy.setPaused(true);
  assert.deepEqual(size(), [1, 1]);
  show(120);
  assert.deepEqual(size(), [1, 1]);
  galaxy.setPaused(false);
  assert.deepEqual(size(), [240, 160]);
  page.hidden = true;
  changed();
  assert.deepEqual(size(), [1, 1]);
  page.hidden = false;
  changed();
  assert.deepEqual(size(), [240, 160]);
});
