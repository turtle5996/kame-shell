import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { api } from "../api";
import { liveFileNotice } from "../liveFiles";
import type { LiveFileItem, Node, Project } from "../types";
import { LiveFileDrawer } from "./LiveFileDrawer";

const item = (id: string, more: Partial<LiveFileItem> = {}): LiveFileItem => ({
  id,
  name: `${id}.md`,
  kind: "note",
  source: "dictation",
  mime_type: "text/markdown",
  size_bytes: 2048,
  created_at: "2026-12-30T01:00:00Z",
  updated_at: "2026-12-30T01:00:00Z",
  ...more,
});
const note = item("note", { title: "회의 메모", project: "kame" });
const zip = item("zip", { name: "data.zip", kind: "file", source: "user", mime_type: "application/zip" });
const node = { id: "n1", name: "맥북", os: "macos", is_main_host: true, mode: "online", accent_color: "" } as unknown as Node;
const project = (id: string, name: string): Project => ({
  id,
  name,
  node_id: "n1",
  root_path: "/",
  kind: "git",
  default_branch: null,
});

let root: Root;
let box: HTMLElement;
let stored: LiveFileItem[];
const onClose = vi.fn();
const idle = () => ({
  status: "idle" as "idle" | "live",
  unreadFiles: 0,
  latestFile: null as LiveFileItem | null,
  clearUnreadFiles: vi.fn(),
  sendLiveFile: vi.fn(() => true),
});

const render = (live = idle()) =>
  act(async () =>
    root.render(
      <LiveFileDrawer
        open
        onClose={onClose}
        live={live}
        projects={[project("p0", "other"), project("p1", "kame")]}
        nodes={[node]}
      />,
    ),
  );
const button = (label: string) => {
  const found = [...box.querySelectorAll("button")].find(
    (b) => b.textContent === label || b.getAttribute("aria-label") === label,
  );
  if (!found) throw new Error(`no button "${label}"`);
  return found;
};
const click = (label: string) => act(async () => button(label).click());
const rows = () => [...box.querySelectorAll<HTMLButtonElement>("li > button")];
const open = (title: string) =>
  act(async () => rows().find((r) => r.textContent!.includes(title))!.click());
const type = (label: string, value: string) =>
  act(async () => {
    const field = box.querySelector<HTMLInputElement | HTMLTextAreaElement>(`[aria-label="${label}"]`)!;
    // Past React's own setter, which would hide the change from it.
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), "value")!.set!.call(field, value);
    field.dispatchEvent(new Event("input", { bubbles: true }));
  });
const pick = async (...files: File[]) => {
  const input = box.querySelector<HTMLInputElement>('input[type="file"]')!;
  Object.defineProperty(input, "files", { value: files, configurable: true });
  await act(async () => void input.dispatchEvent(new Event("change", { bubbles: true })));
};
const escape = () =>
  act(async () => {
    box
      .querySelector("dialog")!
      .dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
  });

beforeEach(async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  stored = [note, zip];
  vi.spyOn(api, "liveFiles").mockImplementation(async () => [...stored]);
  vi.spyOn(api, "liveFile").mockImplementation(async (id) => ({
    item: stored.find((i) => i.id === id)!,
    text: id === "zip" ? null : "# 할 일\n\n**중요**",
  }));
  box = document.body.appendChild(document.createElement("div"));
  root = createRoot(box);
});
afterEach(async () => {
  await act(async () => root.unmount());
  box.remove();
  vi.restoreAllMocks();
  onClose.mockReset();
});

test("lists the notes and files, and filters them", async () => {
  const live = idle();
  await render(live);
  expect(live.clearUnreadFiles).toHaveBeenCalled();
  expect(rows()).toHaveLength(2);
  expect(rows()[0]!.textContent).toMatch(/회의 메모.*받아쓰기.*kame.*2\.0 KB/);
  await click("음성 메모");
  expect(rows().map((r) => r.textContent!.includes("회의 메모"))).toEqual([true]);
  await click("파일");
  expect(rows().map((r) => r.textContent!.includes("data.zip"))).toEqual([true]);
});

test("loads the list again when a file comes in", async () => {
  await render();
  const added = item("new", { title: "새 메모" });
  stored = [added, ...stored];
  const live = { ...idle(), status: "live" as const, unreadFiles: 1, latestFile: added };
  await render(live);
  expect(rows()).toHaveLength(3);
  expect(live.clearUnreadFiles).toHaveBeenCalled();
});

test("shows a note as Markdown and saves what was edited", async () => {
  const update = vi
    .spyOn(api, "updateLiveFile")
    .mockImplementation(async (_, content) => ({ item: { ...note, title: "바뀐 메모" }, text: content }));
  await render();
  await open("회의 메모");
  expect(box.querySelector('[role="heading"]')!.textContent).toBe("할 일");
  expect(box.querySelector("strong")!.textContent).toBe("중요");
  await click("편집");
  expect(button("저장").disabled).toBe(true);
  await type("내용 편집", "# 끝");
  await click("저장");
  expect(update).toHaveBeenCalledWith("note", "# 끝");
  expect(rows()[0]!.textContent).toContain("바뀐 메모");
  await click("미리보기");
  expect(box.querySelector('[role="heading"]')!.textContent).toBe("끝");
});

test("Escape closes it, but not over unsaved changes", async () => {
  await render();
  await open("회의 메모");
  await click("편집");
  await type("내용 편집", "초안");
  await escape();
  expect(onClose).not.toHaveBeenCalled();
  await click("변경 내용 버리기");
  expect(onClose).toHaveBeenCalledTimes(1);
});

test("a file that is not text gets a summary", async () => {
  await render();
  await open("data.zip");
  expect(box.textContent).toContain("미리 볼 수 없는 파일입니다");
  expect(() => button("복사")).toThrow();
  expect(() => button("통화로 보내기")).toThrow();
});

test("uploads a file and shares it with the call", async () => {
  const uploaded = item("up", { name: "up.md", kind: "file", source: "user" });
  const upload = vi.spyOn(api, "uploadLiveFile").mockImplementation(async () => {
    stored = [uploaded, ...stored];
    return uploaded;
  });
  const live = { ...idle(), status: "live" as const };
  await render(live);
  await pick(new File(["hello"], "up.md"));
  await vi.waitFor(() => expect(box.textContent).toContain("파일 1개를 올렸습니다. 1개를 통화에도 공유했습니다."));
  expect(upload).toHaveBeenCalledWith({ name: "up.md", mime_type: "text/markdown", data_base64: btoa("hello") });
  expect(live.sendLiveFile).toHaveBeenCalledWith(uploaded, { text: "hello" });
  expect(rows()).toHaveLength(3);
});

test("shows a small picture itself to the call", async () => {
  const uploaded = item("pic", { name: "a.png", kind: "file", source: "user", mime_type: "image/png" });
  vi.spyOn(api, "uploadLiveFile").mockResolvedValue(uploaded);
  const live = { ...idle(), status: "live" as const };
  await render(live);
  await pick(new File(["png"], "a.png", { type: "image/png" }));
  await vi.waitFor(() =>
    expect(live.sendLiveFile).toHaveBeenCalledWith(uploaded, { imageBase64: btoa("png"), mimeType: "image/png" }),
  );
});

test("refuses a file over 100 MB", async () => {
  const upload = vi.spyOn(api, "uploadLiveFile");
  await render();
  const big = new File(["x"], "big.bin");
  Object.defineProperty(big, "size", { value: 100 * 1024 * 1024 + 1 });
  await pick(big);
  expect(box.querySelector('[role="alert"]')!.textContent).toContain("'big.bin' 파일이 너무 큽니다");
  expect(upload).not.toHaveBeenCalled();
});

test("sends a note to a project, and says when that fails", async () => {
  const dispatch = vi.spyOn(api, "dispatchLiveFile").mockResolvedValue({ mode: "worker", message: "워커를 시작했습니다." });
  await render();
  await open("회의 메모");
  await click("프로젝트로 보내기");
  // The project the note is for comes first.
  expect(box.querySelector("select")!.value).toBe("project:p1");
  await click("워커");
  await type("지시 사항", " 구현해 ");
  await click("전송");
  expect(dispatch).toHaveBeenCalledWith("note", {
    project_id: "p1",
    node_id: "n1",
    mode: "worker",
    instruction: "구현해",
  });
  expect(box.textContent).toContain("워커를 시작했습니다.");
  dispatch.mockRejectedValue(new Error("서버가 오프라인입니다."));
  await click("전송");
  expect(box.querySelector('[role="alert"]')!.textContent).toBe("서버가 오프라인입니다.");
});

test("deletes a file once that is confirmed", async () => {
  const remove = vi.spyOn(api, "deleteLiveFile").mockResolvedValue(undefined);
  await render();
  await open("data.zip");
  await click("삭제");
  expect(remove).not.toHaveBeenCalled();
  await click("정말 삭제");
  expect(remove).toHaveBeenCalledWith("zip");
  expect(rows()).toHaveLength(1);
  expect(box.textContent).toContain("왼쪽 목록에서");
});

test("the message to a call has the text of the file, but not all of a long one", () => {
  expect(liveFileNotice(zip)).toBe("[라이브 보관함 파일 공유] data.zip (id: zip, application/zip, 2048 bytes)");
  expect(liveFileNotice(note, "내용")).toMatch(/\n\n내용$/);
  expect(liveFileNotice(note, "a".repeat(30_000)).length).toBeLessThan(20_200);
});

test("uploads a pasted image and shares it with the call", async () => {
  const uploaded = item("pasted", { name: "clip.png", kind: "file", source: "user", mime_type: "image/png" });
  const upload = vi.spyOn(api, "uploadLiveFile").mockResolvedValue(uploaded);
  const live = { ...idle(), status: "live" as const };
  await render(live);
  const dialog = box.querySelector("dialog")!;
  const event = new Event("paste", { bubbles: true, cancelable: true });
  Object.defineProperty(event, "clipboardData", {
    value: { files: [new File(["png"], "clip.png", { type: "image/png" })] },
  });
  await act(async () => {
    dialog.dispatchEvent(event);
  });
  await vi.waitFor(() =>
    expect(live.sendLiveFile).toHaveBeenCalledWith(uploaded, { imageBase64: btoa("png"), mimeType: "image/png" }),
  );
  expect(upload).toHaveBeenCalledTimes(1);
});
