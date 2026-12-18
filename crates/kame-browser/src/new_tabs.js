// Runs in every document before its own scripts. There is only one tab, so what
// would open in a new one replaces the page instead.
(() => {
  const opensTab = (target) => {
    const name = (target ?? "").trim();
    if (!name || ["_self", "_parent", "_top"].includes(name.toLowerCase())) return false;
    const has = (doc) => [...doc.querySelectorAll("iframe, frame")].some((f) => f.name === name);
    try {
      return !has(document) && !has(top.document);
    } catch {
      return true; // The page around this frame is from another site.
    }
  };
  const retarget = (el, attribute = "target") => {
    const own = el.getAttribute(attribute);
    if (opensTab(own ?? document.querySelector("base[target]")?.target)) {
      el.setAttribute(attribute, "_top");
    }
  };

  // Only the target changes, so the page can still handle or prevent the click.
  addEventListener("click", (event) => {
    const link = event.composedPath().find((el) => el instanceof Element && el.matches("a[href], area[href]"));
    if (link) retarget(link);
  }, true);
  addEventListener("submit", (event) => {
    if (event.submitter?.hasAttribute("formtarget")) retarget(event.submitter, "formtarget");
    else retarget(event.target);
  }, true);
  // Links that were never added to the page have no events to listen to.
  const { click } = HTMLElement.prototype;
  HTMLElement.prototype.click = function () {
    if (this instanceof HTMLAnchorElement && !this.isConnected) retarget(this);
    return click.call(this);
  };

  const open = window.open;
  window.open = function (url, target, ...rest) {
    if (!opensTab(target ?? "_blank")) return open.call(window, url, target, ...rest);
    // Without a URL, the page usually sets the location of the result.
    if (url !== undefined && String(url) !== "") {
      top.location.href = new URL(url, document.baseURI).href;
    }
    return top;
  };
})();
