import assert from "node:assert/strict";
import { test } from "node:test";
import { SentenceBuffer, SpeechQueue, type Utterance } from "../src/voiceStream.ts";

const NOTICE = "코드는 화면을 확인하세요.";

/** Everything that is said when the text comes in pieces of `size`. */
function split(text: string, size = text.length): string[] {
  const buffer = new SentenceBuffer();
  const out: string[] = [];
  for (let at = 0; at < text.length; at += size) out.push(...buffer.push(text.slice(at, at + size)));
  return [...out, ...buffer.flush()];
}

test("sentences are given as soon as they end", () => {
  const buffer = new SentenceBuffer();
  assert.deepEqual(buffer.push("안녕하"), []);
  assert.deepEqual(buffer.push("세요."), []); // could be `3.5`
  assert.deepEqual(buffer.push(" 무엇을 도와"), ["안녕하세요."]);
  assert.deepEqual(buffer.push("드릴까요? 네! 좋"), ["무엇을 도와드릴까요?", "네!"]);
  assert.deepEqual(buffer.push("아요\n다음"), ["좋아요"]);
  assert.deepEqual(buffer.flush(), ["다음"]);
  assert.deepEqual(buffer.flush(), []);
});

test("English sentences, numbers, lists and abbreviations", () => {
  assert.deepEqual(split("Pi is 3.14 today. Use v1.2, e.g. here!\nOk?\n"), ["Pi is 3.14 today.", "Use v1.2, e.g. here!", "Ok?"]);
  assert.deepEqual(split("1. 첫째입니다.\n2. 둘째입니다."), ["1. 첫째입니다.", "2. 둘째입니다."]);
  assert.deepEqual(split("제목\n\n본문입니다\n끝"), ["제목", "본문입니다", "끝"]);
});

test("long sentences are cut at a comma or else a space", () => {
  const words = "단어 ".repeat(25).trim();
  assert.deepEqual(new SentenceBuffer().push(`${words}, ${words}`), [`${words},`]);
  const [first] = new SentenceBuffer().push("단어 ".repeat(50));
  assert.ok(first!.length > 100 && first!.length <= 120);
  assert.deepEqual(new SentenceBuffer().push("가".repeat(200)), []);
});

test("Markdown is not read out", () => {
  assert.deepEqual(split("## **굵게.** [문서. 여기](https://a.b/c) 보세요.\n\n---\n\n- `x` 입니다."), [
    "굵게.",
    "문서. 여기 보세요.",
    "x 입니다.",
  ]);
});

test("code blocks are replaced by one notice each", () => {
  assert.deepEqual(split("보세요:\n```js\nlet a = 1. ;\n\nb();\n```\n끝입니다."), ["보세요:", NOTICE, "끝입니다."]);
  assert.deepEqual(split("````md\n```\nx. y\n```\n````\n중간.\n~~~\nz\n~~~\n끝"), [NOTICE, "중간.", NOTICE, "끝"]);
  assert.deepEqual(split("앞 ```a = 1``` 뒤"), ["앞", NOTICE, "뒤"]);
  assert.deepEqual(split("```sh\nnever closed. really"), [NOTICE]);
});

test("the notice does not wait for the end of the code", () => {
  const buffer = new SentenceBuffer();
  assert.deepEqual(buffer.push("예시``"), []);
  assert.deepEqual(buffer.push("`"), ["예시"]);
  assert.deepEqual(buffer.push("py\nprint(1)\n"), [NOTICE]);
  assert.deepEqual(buffer.push("x. y\n``"), []);
  assert.deepEqual(buffer.push("`\n좋습니다. "), ["좋습니다."]);
});

test("the size of the pieces makes no difference", () => {
  const text =
    "# 제목\n\n안녕하세요! **3.5** 버전입니다. [링크. 둘](http://a.b) 참고하세요\n```ts\na. b\n```\n" +
    `${"긴 문장, ".repeat(40)}끝. \`\`\`x\`\`\` 1. Done? Yes.\n\n~~~\nq\n~~~\n1. 하나\n2. 둘`;
  for (let size = 1; size < 40; size++) assert.deepEqual(split(text, size), split(text), `${size}`);
});

test("very long replies are not read to the end", () => {
  const said = split("이것은 문장입니다. ".repeat(1_000)).join(" ");
  assert.ok(said.length > 1_500 && said.length < 1_800);
});

const tick = () => new Promise((resolve) => setImmediate(resolve));

/** A queue whose preparation and speech end when told to. */
function scripted() {
  const prepared = new Map<string, { done: (u: Utterance) => void; fail: (e: Error) => void; signal: AbortSignal }>();
  const finish = new Map<string, () => void>();
  const ends: (Error | undefined)[] = [];
  const queue = new SpeechQueue(
    (text, signal) => new Promise((done, fail) => prepared.set(text, { done, fail, signal })),
    (error) => ends.push(error),
  );
  const ready = async (text: string) => {
    prepared.get(text)!.done(() => new Promise((resolve) => finish.set(text, resolve)));
    await tick();
  };
  const end = async (text: string) => {
    finish.get(text)!();
    await tick();
  };
  return { queue, prepared, finish, ends, ready, end };
}

test("the next sentences are prepared while one is said", async () => {
  const { queue, prepared, finish, ends, ready, end } = scripted();
  for (const text of ["a", "b", "c", "d"]) queue.add(text);
  assert.deepEqual([...prepared.keys()], ["a", "b"]);
  await ready("b");
  assert.deepEqual([...finish.keys()], []); // in order
  await ready("a");
  assert.deepEqual([...finish.keys()], ["a"]);
  assert.deepEqual([...prepared.keys()], ["a", "b", "c"]);
  await end("a");
  assert.deepEqual([...finish.keys()], ["a", "b"]);
  await ready("c");
  await ready("d");
  for (const text of ["b", "c", "d"]) await end(text);
  assert.deepEqual(ends, []); // more may come
  queue.close();
  queue.close();
  assert.deepEqual(ends, [undefined]);
});

test("an interruption drops the rest and aborts what is being prepared", async () => {
  const { queue, prepared, finish, ends, ready } = scripted();
  for (const text of ["a", "b", "c"]) queue.add(text);
  await ready("a");
  queue.cancel();
  assert.ok(prepared.get("b")!.signal.aborted);
  await ready("b");
  queue.add("d");
  queue.close();
  await tick();
  assert.deepEqual([[...finish.keys()], [...prepared.keys()], ends], [["a"], ["a", "b", "c"], []]);
});

test("an error ends the speech once", async () => {
  const { queue, prepared, ends } = scripted();
  queue.add("a");
  queue.add("b");
  const error = new Error("no voice");
  prepared.get("a")!.fail(error);
  await tick();
  queue.close();
  assert.deepEqual(ends, [error]);
  assert.ok(prepared.get("b")!.signal.aborted);
});

test("bracketed actions are not said", () => {
  for (const size of [1, 3, 100]) {
    assert.deepEqual(split("[캐릭터 상호작용] 안녕하세요! [웃는다. 손을 흔든다.] 반가워[끄덕]", size), ["안녕하세요!", "반가워"]);
    assert.deepEqual(split("[캐릭터 상호작용]", size), []);
    assert.deepEqual(split("a[0], a[i], [1], `[dependencies]`", size), ["a[0], a[i], [1], dependencies"]);
  }
});
