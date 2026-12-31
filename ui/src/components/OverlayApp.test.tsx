import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import {
  OVERLAY_CMD_EVENT,
  OVERLAY_STATE_EVENT,
  OVERLAY_VISIBILITY_EVENT,
  type OverlayState,
} from "../overlayProtocol";

const { invokeMock, emitMock, listeners } = vi.hoisted(() => ({
  invokeMock: vi.fn(),
  emitMock: vi.fn(() => Promise.resolve()),
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: invokeMock,
}));

vi.mock("@tauri-apps/api/event", () => ({
  emit: emitMock,
  listen: vi.fn((name: string, cb: (event: { payload: unknown }) => void) => {
    listeners.set(name, cb);
    return Promise.resolve(() => {
      listeners.delete(name);
    });
  }),
}));

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    onMoved: vi.fn(() => Promise.resolve(() => {})),
    startDragging: vi.fn(() => Promise.resolve()),
  }),
}));

vi.mock("./OrbCanvas", () => ({
  OrbCanvas: () => <div data-testid="orb-canvas" />,
}));

import { OverlayApp } from "./OverlayApp";

const baseState = (more: Partial<OverlayState> = {}): OverlayState => ({
  status: "live",
  muted: false,
  backend: "gemini",
  transcript: [],
  toolStatus: "",
  error: "",
  activeNodeName: "맥북",
  avatar: "kamechar://localhost/char.model3.json",
  avatarKind: "live2d",
  opacity: 0,
  scale: 1.2,
  framing: "full",
  defaultBackend: "gemini",
  screenSharing: false,
  ...more,
});

let root: Root;
let box: HTMLElement;

beforeEach(() => {
  vi.clearAllMocks();
  listeners.clear();
  invokeMock.mockImplementation((cmd: string) => {
    if (cmd === "overlay_is_visible") return Promise.resolve(true);
    if (cmd === "overlay_cursor") return Promise.resolve([0, 0]);
    return Promise.resolve();
  });
  box = document.createElement("div");
  document.body.appendChild(box);
  root = createRoot(box);
});

afterEach(async () => {
  await act(async () => root.unmount());
  box.remove();
});

async function mountWithState(state: OverlayState) {
  await act(async () => {
    root.render(<OverlayApp />);
  });
  await act(async () => {
    listeners.get(OVERLAY_VISIBILITY_EVENT)?.({ payload: { visible: true } });
    listeners.get(OVERLAY_STATE_EVENT)?.({ payload: state });
  });
}

test("collapsed overlay hides muted badge when idle even if muted flag is stale", async () => {
  await mountWithState(baseState({ status: "idle", muted: true, screenSharing: false }));
  expect(box.querySelector("[data-top-badges]")).toBeNull();
  expect(box.querySelector('button[aria-label="음소거 해제"]')).toBeNull();
});

test("collapsed live2d full overlay shows clickable mute badge above character", async () => {
  await mountWithState(baseState({ status: "live", muted: true, screenSharing: false }));
  const row = box.querySelector("[data-top-badges]");
  const muteBtn = row?.querySelector('button[aria-label="음소거 해제"]') as HTMLButtonElement | null;
  expect(muteBtn).not.toBeNull();
  expect(muteBtn?.hasAttribute("data-interactive")).toBe(true);
  expect(row?.textContent).not.toContain("화면 공유 중");

  await act(async () => {
    muteBtn!.click();
  });
  expect(emitMock).toHaveBeenCalledWith(OVERLAY_CMD_EVENT, { type: "toggle_mute" });
});

test("collapsed overlay places screen share badge beside mute badge", async () => {
  await mountWithState(baseState({ status: "live", muted: true, screenSharing: true }));
  const row = box.querySelector("[data-top-badges]");
  expect(row).not.toBeNull();
  const children = [...row!.children];
  expect(children).toHaveLength(2);
  expect(children[0]?.getAttribute("aria-label")).toBe("음소거 해제");
  expect(children[1]?.textContent).toContain("화면 공유 중");
  expect(children[0]?.hasAttribute("data-interactive")).toBe(true);
  expect(children[1]?.hasAttribute("data-interactive")).toBe(true);
});

test("collapsed bust overlay also shows mute and screen share badges together", async () => {
  await mountWithState(baseState({ status: "live", muted: true, screenSharing: true, framing: "bust", avatar: "", avatarKind: undefined }));
  const row = box.querySelector("[data-top-badges]");
  expect(row).not.toBeNull();
  const children = [...row!.children];
  expect(children).toHaveLength(2);
  expect(children[0]?.getAttribute("aria-label")).toBe("음소거 해제");
  expect(children[1]?.textContent).toContain("화면 공유 중");
});
