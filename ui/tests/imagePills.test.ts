import assert from "node:assert/strict";
import { test } from "node:test";
import {
  DraftHistory,
  insertPills,
  mentionedKeys,
  moveFile,
  movePill,
  moveRange,
  nudgePill,
  numberImages,
  pillOf,
  restoreDraft,
  serializeDraft,
  splitDraft,
  splitMarkers,
  withoutPills,
} from "../src/imagePills.ts";

const A = pillOf(7);
const B = pillOf(9);
const files = [
  { key: 7, image: true },
  { key: 8, image: false },
  { key: 9, image: true },
];
const numbers = numberImages(files);
const sent = (draft: string) => serializeDraft(draft, numbers);

test("only images are numbered, in their order", () => {
  assert.deepEqual([...numbers], [[7, 1], [9, 2]]);
});

test("a draft is sent with the numbers of its images", () => {
  assert.equal(sent(`${A} 여기 고치고 ${B} 처럼 바꿔줘`), "[Image #1] 여기 고치고 [Image #2] 처럼 바꿔줘");
  assert.equal(sent(`가${pillOf(3)}나`), "가나");
  assert.deepEqual(splitDraft(`가${A}${B}나`), ["가", 7, 9, "나"]);
  assert.deepEqual([...mentionedKeys(`${B} ${B}`)], [9]);
  assert.equal(withoutPills(`가${A}나😀`), "가나😀");
});

test("reordering the thumbnails renumbers the same mentions", () => {
  const draft = `${A} 다음 ${B}`;
  const before = moveFile(files, 9, 7, false);
  assert.deepEqual(before.map((f) => f.key), [9, 7, 8]);
  assert.equal(serializeDraft(draft, numberImages(before)), "[Image #2] 다음 [Image #1]");
  assert.deepEqual(moveFile(files, 7, 9, true).map((f) => f.key), [8, 9, 7]);
  assert.deepEqual(moveFile(files, 7, 7, true), files);
  // Without its image, a mention goes and the others move up.
  assert.equal(serializeDraft(draft, numberImages(files.slice(1))), " 다음 [Image #1]");
});

test("markers in a message become numbers, unless there is no such image", () => {
  assert.deepEqual(splitMarkers("[Image #1] 을 [이미지 #2]처럼", 2), [1, " 을 ", 2, "처럼"]);
  assert.deepEqual(splitMarkers("[Image #3] [Image #0] [Image 1]", 2), ["[Image #3] [Image #0] [Image 1]"]);
  assert.deepEqual(splitMarkers("[Image #1]", 0), ["[Image #1]"]);
  assert.deepEqual(splitMarkers("", 1), []);
});

test("a copied draft can be pasted back", () => {
  const draft = `${A} 과 ${B}`;
  assert.equal(restoreDraft(sent(draft), numbers), draft);
  assert.equal(restoreDraft("[Image #5]", numbers), "[Image #5]");
});

test("images go in at the cursor, followed by one space", () => {
  assert.deepEqual(insertPills("", 0, 0, [7, 9]), { text: `${A} ${B} `, cursor: 6 });
  assert.deepEqual(insertPills("가 나", 1, 1, [7]), { text: `가${A} 나`, cursor: 4 });
  assert.deepEqual(insertPills("가나다", 1, 2, [7]), { text: `가${A} 다`, cursor: 4 });
});

test("a mention moves anywhere in the text, with its space", () => {
  assert.deepEqual(movePill(`${A} 고쳐줘`, 0, 6), { text: `고쳐줘${A} `, cursor: 5 });
  assert.deepEqual(movePill(`고쳐 ${A} 줘`, 3, 0), { text: `${A} 고쳐 줘`, cursor: 2 });
  assert.deepEqual(movePill(`${A} 가 ${B} 나`, 5, 0), { text: `${B} ${A} 가 나`, cursor: 2 });
  assert.deepEqual(movePill(`${A} 가`, 0, 2), { text: `${A} 가`, cursor: 2 });
  assert.deepEqual(movePill(`${A} 가`, 0, 3), { text: `${A} 가`, cursor: 2 });
});

test("selected text moves as it is", () => {
  assert.deepEqual(moveRange("abcd", 0, 2, 3), { text: "cabd", cursor: 3 });
  assert.deepEqual(moveRange("abcd", 2, 4, 1), { text: "acdb", cursor: 3 });
});

test("arrows move a mention by whole characters", () => {
  assert.deepEqual(nudgePill(`가👨‍👩‍👧${A}나`, 9, -1), { text: `가${A}👨‍👩‍👧나`, cursor: 3 });
  assert.deepEqual(nudgePill(`${A}${B}`, 0, 1), { text: `${B}${A}`, cursor: 4 });
  assert.deepEqual(nudgePill(`${A}가`, 0, -1), { text: `${A}가`, cursor: 2 });
  assert.deepEqual(nudgePill(`가${A}`, 1, 1), { text: `가${A}`, cursor: 3 });
});

test("undo takes back what was typed in one go, and pills on their own", () => {
  const history = new DraftHistory();
  const step = (text: string) => ({ text, cursor: text.length });
  history.record(step("a"), true, 0);
  history.record(step("ab"), true, 100);
  history.record(step(`ab${A}`), false, 200);
  history.record(step(`ab${A}c`), true, 300);
  assert.equal(history.go(-1)?.text, `ab${A}`);
  assert.equal(history.go(-1)?.text, "ab");
  assert.equal(history.go(1)?.text, `ab${A}`);
  assert.equal(history.go(-1)?.text, "ab");
  assert.equal(history.go(-1)?.text, "");
  assert.equal(history.go(-1), undefined);
  history.record(step("x"));
  assert.equal(history.go(1), undefined);
});
