import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { ComputerApproval } from "../pointerBridge";
import { ComputerApprovals } from "./ComputerApprovals";

let root: Root;
let box: HTMLElement;
beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  box = document.body.appendChild(document.createElement("div"));
  root = createRoot(box);
});
afterEach(async () => {
  await act(async () => root.unmount());
  box.remove();
  vi.unstubAllGlobals();
});

const button = (label: string) => [...box.querySelectorAll("button")].find((b) => b.textContent === label)!;
const approval = (id: string, answer: ComputerApproval["answer"]): ComputerApproval => ({
  id, nodeId: "desk", prompt: "메일 앱에서 '보내기'를 누를까요?", answer,
});

test("a double click answers once, and a failed answer can be tried again", async () => {
  const alert = vi.fn();
  vi.stubGlobal("alert", alert);
  let fail!: (e: Error) => void;
  const answer = vi.fn(() => new Promise<void>((_, reject) => { fail = reject; }));
  await act(async () => root.render(<ComputerApprovals approvals={[approval("a", answer)]} nodes={[]} />));
  expect(box.textContent).toContain("메일 앱에서 '보내기'를 누를까요?");

  // Both clicks come before React draws the disabled buttons.
  act(() => { button("승인").click(); button("승인").click(); });
  act(() => button("거절").click());
  expect(answer.mock.calls).toEqual([["approve"]]);
  expect(button("승인").disabled && button("거절").disabled).toBe(true);

  await act(async () => fail(new Error("연결 끊김")));
  expect(alert).not.toHaveBeenCalled();
  expect(box.textContent).toContain("연결 끊김");
  act(() => button("거절").click());
  expect(answer.mock.calls).toEqual([["approve"], ["reject"]]);
});

test("the next approval can be answered while the one before is still in flight", async () => {
  const pending = vi.fn(() => new Promise<void>(() => {}));
  await act(async () => root.render(<ComputerApprovals approvals={[approval("a", pending)]} nodes={[]} />));
  act(() => button("승인").click());
  await act(async () => root.render(<ComputerApprovals approvals={[approval("b", pending)]} nodes={[]} />));
  expect(button("승인").disabled).toBe(false);
  await act(async () => root.render(<ComputerApprovals approvals={[]} nodes={[]} />));
  expect(box.textContent).toBe("");
});
