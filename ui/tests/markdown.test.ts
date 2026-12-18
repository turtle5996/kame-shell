import assert from "node:assert/strict";
import { test } from "node:test";
import { localPath, parseInline, parseMarkdown, parseVisual, plainText } from "../src/markdown.ts";
import type { Block } from "../src/markdown.ts";

const kinds = (source: string) => parseMarkdown(source).map((b) => b.kind);
const only = <K extends Block["kind"]>(source: string, kind: K) => {
  const found = parseMarkdown(source).filter((b) => b.kind === kind);
  assert.equal(found.length, 1, `${kind} in ${source}`);
  return found[0] as Extract<Block, { kind: K }>;
};
const text = (value: string) => ({ kind: "text", text: value });

test("a GFM table keeps alignment, inline markup and escaped pipes", () => {
  const source = "비교:\n| 이름 | 값 | c |\n|:---|:-:|--:|\n| **TCP** | `a \\| b` |\n| x | y | z | extra |\n\n끝";
  assert.deepEqual(kinds(source), ["paragraph", "table", "paragraph"]);
  const table = only(source, "table");
  assert.deepEqual(table.align, ["left", "center", "right"]);
  assert.deepEqual(table.head.map(plainText), ["이름", "값", "c"]);
  assert.deepEqual(table.rows[0], [
    [{ kind: "strong", children: [text("TCP")] }],
    [{ kind: "code", text: "a | b" }],
    [],
  ]);
  assert.deepEqual(table.rows[1]!.map(plainText), ["x", "y", "z"]);
  assert.deepEqual(kinds("a | b\n그냥 글"), ["paragraph"]);
});

test("::kame-visual directives are read, also in the middle of a text", () => {
  assert.deepEqual(parseVisual('::kame-visual{file="/tmp/a b.html" title="TCP {1}"}'), {
    path: "/tmp/a b.html",
    title: "TCP {1}",
  });
  assert.deepEqual(parseVisual("::kame-visual{title='T' file='file:///tmp/%ED%95%9C.html'}"), {
    path: "/tmp/한.html",
    title: "T",
  });
  assert.equal(parseVisual('::kame-visual{file="/tmp/a.html"}')?.title, "a.html");
  assert.equal(parseVisual('::kame-visual{title="x"}'), null);
  assert.equal(parseVisual('::kame-visual{file="/tmp/a.html"'), null);

  assert.deepEqual(kinds('보세요\n::kame-visual{file="/a.html"}\n끝'), ["paragraph", "visual", "paragraph"]);
  assert.equal(only('::kame-visual{file="/a.png"}', "visual").image, true);
  assert.deepEqual(kinds('```\n::kame-visual{file="/a.html"}\n```'), ["code"]);
});

test("a link to a local page is followed by the live page, once", () => {
  const source = "열기: [애니메이션](file:///Users/me/tcp-udp-animation.html)\n다음 줄";
  assert.deepEqual(kinds(source), ["paragraph", "visual"]);
  assert.deepEqual(only(source, "visual"), {
    kind: "visual",
    path: "/Users/me/tcp-udp-animation.html",
    title: "애니메이션",
    image: false,
  });
  assert.equal(only(`${source}\n\n다시 [x](file:///Users/me/tcp-udp-animation.html)`, "visual").title, "애니메이션");
  const list = only("- **[a](file:///a.htm)**\n- b", "list");
  assert.deepEqual(list.items[0]!.blocks.map((b) => b.kind), ["paragraph", "visual"]);
  assert.deepEqual(kinds("| a |\n|---|\n| [p](/p.html) |"), ["table", "visual"]);
  // Not while the link is still being written, nor for pages elsewhere.
  assert.deepEqual(kinds("[a](file:///a.html"), ["paragraph"]);
  assert.deepEqual(kinds("[a](https://a.com/a.html)"), ["paragraph"]);
});

test("local images are shown in place, as image or as link", () => {
  for (const ext of ["svg", "png", "jpg", "jpeg", "webp", "gif", "PNG"]) {
    const image = { kind: "image", path: `/a/b c.${ext}`, alt: "그림" };
    assert.deepEqual(parseInline(`![그림](file:///a/b%20c.${ext})`), [image]);
    assert.deepEqual(parseInline(`[그림](file:///a/b c.${ext})`), [image]);
    assert.deepEqual(parseInline(`[그림](<file:///a/b c.${ext}> "제목")`), [image]);
  }
  assert.deepEqual(parseInline("![](file:///a/x.svg)"), [{ kind: "image", path: "/a/x.svg", alt: "x.svg" }]);
  assert.equal(parseInline("![a](https://evil.com/x.png)")[0]?.kind, "link");
  assert.equal(parseInline("[a](file:///a/main.rs)")[0]?.kind, "file");
});

test("local paths on any system", () => {
  assert.equal(localPath("file:///C:/a/b.html#top"), "C:/a/b.html");
  assert.equal(localPath("file://localhost/a/100%.html"), "/a/100%.html");
  assert.equal(localPath("//evil.com/a.html"), null);
  assert.equal(localPath("https://a.com"), null);
});

test("inline markup nests, and stays text where it is none", () => {
  assert.deepEqual(parseInline("**굵게 *기울임***은 ~~취소~~"), [
    { kind: "strong", children: [text("굵게 "), { kind: "em", children: [text("기울임")] }] },
    text("은 "),
    { kind: "strike", children: [text("취소")] },
  ]);
  assert.deepEqual(parseInline("***a***"), [
    { kind: "strong", children: [{ kind: "em", children: [text("a")] }] },
  ]);
  for (const plain of ["2 * 3 * 4", "snake_case_name", "**열린", "`열린", "[a] (b)", "~5 ~6", "a ** b"]) {
    assert.deepEqual(parseInline(plain), [text(plain)]);
  }
  assert.deepEqual(parseInline("`**a**`"), [{ kind: "code", text: "**a**" }]);
  assert.deepEqual(parseInline("\\*a\\*"), [text("*a*")]);
  assert.deepEqual(parseInline("(https://a.com/b)입니다"), [
    text("("),
    { kind: "link", href: "https://a.com/b", children: [text("https://a.com/b")] },
    text(")입니다"),
  ]);
  assert.deepEqual(parseInline("[위키](https://a.org/x_(y))"), [
    { kind: "link", href: "https://a.org/x_(y)", children: [text("위키")] },
  ]);
});

test("no link runs a script", () => {
  for (const target of ["javascript:alert(1)", "JavaScript:alert(1)", "data:text/html,x", "vbscript:x"]) {
    assert.deepEqual(parseInline(`[a](${target})`), [text("a")]);
  }
  assert.deepEqual(parseInline("<script>x</script>"), [text("<script>x</script>")]);
});

test("headings, rules, quotes and code", () => {
  assert.deepEqual(kinds("# A\n글\n## C#\n---\n> 인용\n> - a\n\n#tag"), [
    "heading", "paragraph", "heading", "rule", "quote", "paragraph",
  ]);
  assert.equal(plainText(only("## C#", "heading").children), "C#");
  assert.deepEqual(only("```ts title=x\nconst a = `b`;\n\n# no\n```\n", "code"), {
    kind: "code", lang: "ts", text: "const a = `b`;\n\n# no",
  });
  assert.equal(only("````\n```\n````", "code").text, "```");
  assert.equal(only("```py\nstill streaming", "code").text, "still streaming");
});

test("lists nest, continue over gaps and keep their number", () => {
  const list = only("3. a\n   - b\n   - c\n\n   ```\n   code\n   ```\n\n4. d\n이어서", "list");
  assert.deepEqual([list.ordered, list.start, list.items.length], [true, 3, 2]);
  assert.deepEqual(list.items[0]!.blocks.map((b) => b.kind), ["paragraph", "list", "code"]);
  assert.deepEqual(only("- [x] a\n- [ ] b\n* c", "list").items.map((i) => i.checked), [true, false, undefined]);
  assert.deepEqual(kinds("- a\n1. b\n\n글"), ["list", "list", "paragraph"]);
  assert.deepEqual(kinds("  - a\n- b"), ["list", "list"]);
});

test("any text ends, however broken or deep", () => {
  for (const part of [">", "- ", "[", "**a ", "`", "![", "*", "| a ", "_a_"]) {
    parseMarkdown(part.repeat(3000));
  }
  const all = "# a\n| a | b |\n|---|---|\n| **x** | [y](file:///a.html) |\n\n1. x\n   - y\n\n```js\nz\n```\n> q";
  for (let i = 0; i <= all.length; i++) parseMarkdown(all.slice(0, i));
});
