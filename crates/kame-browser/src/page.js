// Functions that run in the page. Each returns `{error}` while the element
// cannot be used; the caller retries for a while.
({
  // Scrolls to the element and returns the point to click.
  click(selector) {
    const el = document.querySelector(selector);
    if (!el) return { error: "nothing matches" };
    if (el.matches(":disabled")) return { error: "it is disabled" };
    el.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
    const box = [...el.getClientRects()].find((r) => r.width > 0 && r.height > 0);
    if (!box) return { error: "it is not visible" };
    const x = box.x + box.width / 2;
    const y = box.y + box.height / 2;
    const hit = document.elementFromPoint(x, y);
    if (!hit) return { error: "it is outside the viewport" };
    if (!el.contains(hit) && hit.closest("label")?.control !== el) {
      const id = hit.id ? `#${hit.id}` : "";
      const classes = [...hit.classList].map((c) => `.${c}`).join("");
      return { error: `it is covered by <${hit.localName}${id}${classes}>` };
    }
    return { x, y };
  },
  // Focuses the element with the caret after its text.
  focus(selector) {
    const el = document.querySelector(selector);
    if (!el) return { error: "nothing matches" };
    const typed = ["text", "search", "url", "tel", "email", "password", "number"];
    const isField = el.localName === "textarea" || (el.localName === "input" && typed.includes(el.type));
    if (!isField && !el.isContentEditable) return { error: "it is not a text field" };
    if (el.matches(":disabled") || el.readOnly) return { error: "it is disabled or read-only" };
    el.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
    el.focus();
    if (!el.matches(":focus, :focus-within")) return { error: "it cannot be focused" };
    if (isField) {
      // Emails and numbers have no selection, so they are selected whole first.
      try {
        el.setSelectionRange(el.value.length, el.value.length);
      } catch {
        el.select();
        getSelection().collapseToEnd();
      }
    } else {
      const range = document.createRange();
      range.selectNodeContents(el);
      range.collapse(false);
      const selection = getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
    }
    return {};
  },
})
