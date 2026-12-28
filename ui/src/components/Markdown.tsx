import { isTauri } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { memo, useEffect, useMemo, useState, type ReactNode } from "react";
import { api } from "../api";
import { downloadFile } from "../finder";
import { parseMarkdown, type Block, type Inline } from "../markdown";
import { baseName } from "../paths";
import { Lightbox } from "./Attachments";
import { DownloadIcon } from "./Icons";
import { ImageLightboxModal } from "./ImageViewer";

/** Opens a link outside the app: in the default browser, or the mail app for an address. */
export function openExternal(href: string) {
  if (isTauri()) void openUrl(href).catch((e) => console.error("Could not open the link", e));
  else window.open(href, "_blank", "noreferrer");
}

/** What an AI wrote. Only React elements are made from it, never HTML. */
export const Markdown = memo(function Markdown({ content }: { content: string }) {
  const blocks = useMemo(() => parseMarkdown(content), [content]);
  return (
    <div className="flex min-w-0 flex-col gap-2.5 break-words">
      <Blocks blocks={blocks} />
    </div>
  );
});

// Keys by position: text is only added at the end, so a running page is never reloaded.
const Blocks = ({ blocks }: { blocks: Block[] }) =>
  blocks.map((block, i) => <BlockView key={i} block={block} />);

const HEADINGS = ["text-lg", "text-base", "text-sm"];

function BlockView({ block }: { block: Block }): ReactNode {
  switch (block.kind) {
    case "paragraph":
      // Not a <p>: images in it bring their own dialog.
      return (
        <div className="whitespace-pre-wrap">
          <Inlines nodes={block.children} />
        </div>
      );
    case "heading":
      return (
        <div
          role="heading"
          aria-level={block.level}
          className={`mt-1.5 font-semibold first:mt-0 ${HEADINGS[block.level - 1] ?? "text-sm text-muted"}`}
        >
          <Inlines nodes={block.children} />
        </div>
      );
    case "code":
      return <CodeBlock lang={block.lang} text={block.text} />;
    case "quote":
      return (
        <blockquote className="flex flex-col gap-2 border-l-2 border-line pl-3 text-muted">
          <Blocks blocks={block.blocks} />
        </blockquote>
      );
    case "list": {
      const List = block.ordered ? "ol" : "ul";
      return (
        <List
          start={block.ordered ? block.start : undefined}
          className={`flex flex-col gap-1 pl-6 marker:text-muted ${block.ordered ? "list-decimal" : "list-disc"}`}
        >
          {block.items.map((item, i) => (
            <li key={i} className={item.checked === undefined ? "" : "relative list-none"}>
              {item.checked !== undefined && (
                <input
                  type="checkbox"
                  checked={item.checked}
                  disabled
                  aria-label={item.checked ? "완료" : "미완료"}
                  className="absolute top-[3px] -left-5 accent-shell"
                />
              )}
              <div className="flex min-w-0 flex-col gap-1.5">
                <Blocks blocks={item.blocks} />
              </div>
            </li>
          ))}
        </List>
      );
    }
    case "table":
      return (
        <div className="overflow-x-auto rounded-xl border border-line bg-ink/80">
          <table className="w-full border-collapse text-left">
            <thead className="border-b border-line bg-raised/70 text-xs font-semibold">
              <tr>
                {block.head.map((cell, i) => (
                  <th
                    key={i}
                    scope="col"
                    style={{ textAlign: block.align[i] }}
                    className="px-3 py-2 font-semibold whitespace-nowrap"
                  >
                    <Inlines nodes={cell} />
                  </th>
                ))}
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {block.rows.map((row, r) => (
                <tr key={r} className="hover:bg-raised/40">
                  {row.map((cell, i) => (
                    <td
                      key={i}
                      style={{ textAlign: block.align[i] }}
                      className="min-w-20 px-3 py-2 align-top whitespace-pre-wrap"
                    >
                      <Inlines nodes={cell} />
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );
    case "visual":
      return block.image ? (
        <div>
          <LocalImage path={block.path} alt={block.title} />
        </div>
      ) : (
        <VisualFrame path={block.path} title={block.title} />
      );
    case "rule":
      return <hr className="my-1 border-line" />;
  }
}

const Inlines = ({ nodes }: { nodes: Inline[] }) =>
  nodes.map((node, i) => <InlineView key={i} node={node} />);

const LINK = "text-shell underline decoration-shell/40 underline-offset-2 hover:decoration-shell";

function InlineView({ node }: { node: Inline }): ReactNode {
  switch (node.kind) {
    case "text":
      return node.text;
    case "code":
      return (
        <code className="rounded-md border border-line bg-ink px-1.5 py-px font-mono text-[0.92em]">
          {node.text}
        </code>
      );
    case "strong":
      return (
        <strong className="font-semibold">
          <Inlines nodes={node.children} />
        </strong>
      );
    case "em":
      return (
        <em>
          <Inlines nodes={node.children} />
        </em>
      );
    case "strike":
      return (
        <del className="text-muted">
          <Inlines nodes={node.children} />
        </del>
      );
    case "link":
      return (
        <a
          href={node.href}
          title={node.href}
          target="_blank"
          rel="noreferrer"
          className={LINK}
          onClick={(e) => {
            e.preventDefault();
            openExternal(node.href);
          }}
        >
          <Inlines nodes={node.children} />
        </a>
      );
    case "image":
      return <LocalImage path={node.path} alt={node.alt} />;
    case "file":
      return node.page ? (
        <PageLink path={node.path}>
          <Inlines nodes={node.children} />
        </PageLink>
      ) : (
        // The WebView may not open files of the disk.
        <span title={node.path} className="underline decoration-muted/60 decoration-dotted underline-offset-2">
          <Inlines nodes={node.children} />
        </span>
      );
  }
}

function CodeBlock({ lang, text }: { lang: string; text: string }) {
  const [copied, setCopied] = useState<boolean>();
  useEffect(() => {
    if (copied === undefined) return;
    const timer = setTimeout(() => setCopied(undefined), 1600);
    return () => clearTimeout(timer);
  }, [copied]);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  };
  return (
    <div className="overflow-hidden rounded-xl border border-line bg-ink">
      <div className="flex items-center justify-between border-b border-line bg-raised/70 py-1 pr-1.5 pl-3 text-xs text-muted">
        <span className="font-mono">{lang || "text"}</span>
        <button type="button" onClick={() => void copy()} className={BAR_BUTTON}>
          <span aria-live="polite">
            {copied === undefined ? "복사" : copied ? "복사됨" : "복사 실패"}
          </span>
        </button>
      </div>
      <pre className="overflow-x-auto px-3 py-2.5 font-mono text-xs leading-relaxed">
        <code>{text}</code>
      </pre>
    </div>
  );
}

const BAR_BUTTON = "shrink-0 rounded-md px-2 py-0.5 text-xs text-muted hover:bg-line hover:text-text";

function LocalImage({ path, alt }: { path: string; alt: string }) {
  const [open, setOpen] = useState(false);
  const [broken, setBroken] = useState(false);
  const [saveState, setSaveState] = useState<"idle" | "saving" | "saved" | "error">("idle");
  const src = api.previewUrl(path);
  const dlUrl = api.previewUrl(path, true);
  const filename = baseName(path) || alt || "image";
  if (broken || !src) {
    return (
      <span title={path} className="text-muted">
        {alt} (이미지를 불러오지 못했습니다)
      </span>
    );
  }
  const download = async (e: React.MouseEvent) => {
    e.stopPropagation();
    if (saveState === "saving") return;
    setSaveState("saving");
    try {
      await downloadFile(dlUrl, filename);
      setSaveState("saved");
      setTimeout(() => setSaveState("idle"), 1800);
    } catch {
      setSaveState("error");
      setTimeout(() => setSaveState("idle"), 2500);
    }
  };
  return (
    <>
      <span className="group relative my-1 inline-block max-w-full align-top">
        <button
          type="button"
          onClick={() => setOpen(true)}
          title={`${alt} · 크게 보기`}
          className="block max-w-full rounded-lg"
        >
          <img
            src={src}
            alt={alt}
            loading="lazy"
            decoding="async"
            draggable
            onDragStart={(e) => {
              e.dataTransfer.setData("DownloadURL", `application/octet-stream:${filename}:${dlUrl}`);
              e.dataTransfer.setData("text/uri-list", dlUrl);
            }}
            onError={() => setBroken(true)}
            className="max-h-96 max-w-full rounded-lg border border-line"
          />
        </button>
        <button
          type="button"
          aria-label={`${filename} 다운로드`}
          title="다운로드 폴더에 저장"
          onClick={(e) => void download(e)}
          className="absolute top-2 right-2 flex items-center gap-1 rounded-md border border-line bg-ink/85 px-1.5 py-1 text-[11px] text-text opacity-0 transition-opacity hover:bg-raised group-hover:opacity-100 focus-visible:opacity-100"
        >
          <DownloadIcon size={13} />
          {saveState === "saved" && <span>저장됨</span>}
          {saveState === "error" && <span>실패</span>}
        </button>
      </span>
      {open && (
        <ImageLightboxModal src={src} label={alt || filename} downloadUrl={dlUrl} downloadName={filename} onClose={() => setOpen(false)} />
      )}
    </>
  );
}

/**
 * A page that an AI made. Without `allow-same-origin` its scripts run, but
 * reach neither this window nor anything stored by it. They can read their own
 * address though, and with it the token.
 */
function PageFrame(props: { path: string; title: string; className?: string; height?: number }) {
  return (
    <iframe
      src={api.previewUrl(props.path) || undefined}
      title={props.title}
      sandbox="allow-scripts"
      referrerPolicy="no-referrer"
      loading="lazy"
      style={{ height: props.height }}
      className={`block w-full border-0 ${props.className ?? ""}`}
    />
  );
}

const PageLightbox = (props: { path: string; title: string; onClose: () => void }) => (
  <Lightbox label={props.title} onClose={props.onClose}>
    <PageFrame path={props.path} title={props.title} className="lightbox-page" />
  </Lightbox>
);

/** Opens the page in the window itself: the desktop WebView opens no new ones. */
function PageLink({ path, children }: { path: string; children: ReactNode }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button type="button" title={path} onClick={() => setOpen(true)} className={`text-left ${LINK}`}>
        {children}
      </button>
      {open && <PageLightbox path={path} title={path} onClose={() => setOpen(false)} />}
    </>
  );
}

function VisualFrame({ path, title }: { path: string; title: string }) {
  const [tall, setTall] = useState(false);
  const [open, setOpen] = useState(false);
  return (
    <figure className="overflow-hidden rounded-xl border border-line bg-ink">
      <figcaption className="flex items-center gap-1 border-b border-line bg-raised/70 py-1 pr-1.5 pl-3">
        <span title={path} className="min-w-0 flex-1 truncate text-xs font-semibold">
          {title}
        </span>
        <button
          type="button"
          onClick={() => setTall(!tall)}
          title={tall ? "420px로 줄이기" : "640px로 늘리기"}
          className={BAR_BUTTON}
        >
          높이 전환
        </button>
        <button type="button" onClick={() => setOpen(true)} className={BAR_BUTTON}>
          크게 보기
        </button>
      </figcaption>
      <PageFrame path={path} title={title} height={tall ? 640 : 420} />
      {open && <PageLightbox path={path} title={title} onClose={() => setOpen(false)} />}
    </figure>
  );
}
