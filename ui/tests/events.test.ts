import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { afterEach, beforeEach, mock, test } from "node:test";
import type { Link } from "../src/api.ts";

// The sources leave out the extension of what they import, as Vite allows.
registerHooks({
  resolve: (specifier, context, next) =>
    next(/^\.\.?\/\w+$/.test(specifier) ? `${specifier}.ts` : specifier, context),
});

class FakeSocket {
  static CONNECTING = 0;
  static OPEN = 1;
  static CLOSED = 3;
  static all: FakeSocket[] = [];
  readyState = FakeSocket.CONNECTING;
  sent: string[] = [];
  onopen?: () => void;
  onmessage?: (frame: { data: string }) => void;
  onclose?: () => void;
  constructor() {
    FakeSocket.all.push(this);
  }
  send(data: string) {
    this.sent.push(data);
  }
  receive(data: string) {
    this.onmessage?.({ data });
  }
  open() {
    this.readyState = FakeSocket.OPEN;
    this.onopen?.();
  }
  close() {
    if (this.readyState === FakeSocket.CLOSED) return;
    this.readyState = FakeSocket.CLOSED;
    this.onclose?.();
  }
}

const page = Object.assign(new EventTarget(), { visibilityState: "visible" });
const win = Object.assign(new EventTarget(), {
  setTimeout: (run: () => void, ms: number) => setTimeout(run, ms),
});
Object.assign(globalThis, { window: win, document: page, WebSocket: FakeSocket });

const { openEvents } = await import("../src/api.ts");

/** Lets what was awaited go on; the timers are fake. */
const settle = async () => {
  for (let i = 0; i < 10; i++) await Promise.resolve();
};
const tick = async (ms: number) => {
  mock.timers.tick(ms);
  await settle();
};
const last = () => FakeSocket.all.at(-1)!;

let links: Link[];
let stop: () => void;
beforeEach(async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  FakeSocket.all = [];
  links = [];
  stop = openEvents((link) => links.push(link));
  await settle();
});
afterEach(() => {
  stop();
  mock.timers.reset();
});

test("a short drop does not look offline, a longer one does", async () => {
  last().open();
  last().close();
  assert.deepEqual(links, ["connecting", "online", "connecting"]);
  await tick(500);
  assert.equal(FakeSocket.all.length, 2);
  last().close();
  assert.equal(links.at(-1), "offline");
  await tick(1_000);
  last().open();
  assert.equal(links.at(-1), "online");
});

test("a socket that hangs while connecting is replaced once", async () => {
  await tick(5_999);
  assert.equal(last().readyState, FakeSocket.CONNECTING);
  await tick(1);
  assert.equal(last().readyState, FakeSocket.CLOSED);
  await tick(500);
  assert.equal(FakeSocket.all.length, 2);
  last().open();
  await tick(60_000);
  assert.equal(last().readyState, FakeSocket.OPEN);
  assert.equal(FakeSocket.all.length, 2);
});

test("waking up reconnects at once unless connected", async () => {
  last().open();
  win.dispatchEvent(new Event("online"));
  await settle();
  assert.equal(FakeSocket.all.length, 1);

  last().close();
  page.visibilityState = "hidden";
  page.dispatchEvent(new Event("visibilitychange"));
  await settle();
  assert.equal(FakeSocket.all.length, 1);
  page.visibilityState = "visible";
  page.dispatchEvent(new Event("visibilitychange"));
  await settle();
  assert.equal(FakeSocket.all.length, 2);
  // The retry that was due is dropped.
  await tick(500);
  assert.equal(FakeSocket.all.length, 2);

  stop();
  win.dispatchEvent(new Event("online"));
  await settle();
  assert.equal(FakeSocket.all.length, 2);
});

test("stale sockets that stop answering pings are replaced", async () => {
  last().open();
  await tick(20_000);
  assert.deepEqual(last().sent, ["ping"]);
  last().receive("pong");

  // Next idle ping gets no pong within 10s, so the dead socket is replaced.
  await tick(20_000);
  assert.equal(last().sent.length, 2);
  await tick(9_999);
  assert.equal(last().readyState, FakeSocket.OPEN);
  await tick(1);
  assert.equal(last().readyState, FakeSocket.CLOSED);
  await tick(500);
  assert.equal(FakeSocket.all.length, 2);
});
