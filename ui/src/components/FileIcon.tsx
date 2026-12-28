import { memo, type ReactNode } from "react";
import { fileKind, type FileKind } from "../fileKind";

/** Drawn on a 16×16 grid with the color as the stroke. */
const ICONS: Record<FileKind, { color: string; art: ReactNode }> = {
  typescript: {
    color: "#38bdf8",
    art: (
      <>
        <Tile />
        <path d="M3.8 6.2h3.9M5.75 6.2v5M12.2 7c-.3-.55-.85-.85-1.5-.85-.85 0-1.45.45-1.45 1.15 0 1.65 3.1.85 3.1 2.6 0 .8-.65 1.3-1.6 1.3-.8 0-1.4-.35-1.7-.95" />
      </>
    ),
  },
  javascript: {
    color: "#facc15",
    art: (
      <>
        <Tile />
        <path d="M6.6 6.2v3.6c0 .9-.5 1.4-1.3 1.4-.6 0-1.05-.3-1.3-.8M12.2 7c-.3-.55-.85-.85-1.5-.85-.85 0-1.45.45-1.45 1.15 0 1.65 3.1.85 3.1 2.6 0 .8-.65 1.3-1.6 1.3-.8 0-1.4-.35-1.7-.95" />
      </>
    ),
  },
  rust: {
    color: "#fb923c",
    art: (
      <>
        <circle cx="8" cy="8" r="4.4" />
        <circle cx="8" cy="8" r="1.5" />
        <path d="M8 1.6v2M8 12.4v2M1.6 8h2M12.4 8h2M3.5 3.5l1.4 1.4M11.1 11.1l1.4 1.4M12.5 3.5l-1.4 1.4M4.9 11.1l-1.4 1.4" />
      </>
    ),
  },
  python: {
    color: "#60a5fa",
    art: (
      <>
        <path d="M10.5 7.8V3.6c0-1-.8-1.8-1.8-1.8H7.3c-1 0-1.8.8-1.8 1.8v1.6H8M5.5 5.2H3.6c-1 0-1.8.8-1.8 1.8v2c0 1 .8 1.8 1.8 1.8M10.5 7.8H7.3" />
        <path
          stroke="#fbbf24"
          d="M5.5 8.2v4.2c0 1 .8 1.8 1.8 1.8h1.4c1 0 1.8-.8 1.8-1.8v-1.6H8M10.5 10.8h1.9c1 0 1.8-.8 1.8-1.8V7c0-1-.8-1.8-1.8-1.8"
        />
      </>
    ),
  },
  json: {
    color: "#fbbf24",
    art: (
      <path d="M6 2.5H5.2c-1 0-1.7.7-1.7 1.7v2c0 1-.6 1.8-1.7 1.8 1.1 0 1.7.8 1.7 1.8v2c0 1 .7 1.7 1.7 1.7H6M10 2.5h.8c1 0 1.7.7 1.7 1.7v2c0 1 .6 1.8 1.7 1.8-1.1 0-1.7.8-1.7 1.8v2c0 1-.7 1.7-1.7 1.7H10" />
    ),
  },
  markdown: {
    color: "#22d3ee",
    art: (
      <>
        <rect x="1.3" y="3.5" width="13.4" height="9" rx="1.6" />
        <path d="M3.7 10V6l2 2.3 2-2.3v4M11.3 6v3.8M9.7 8.4l1.6 1.6 1.6-1.6" />
      </>
    ),
  },
  html: { color: "#f97316", art: <path d="M4.8 4.5 1.5 8l3.3 3.5M11.2 4.5 14.5 8l-3.3 3.5M9.2 3 6.8 13" /> },
  css: { color: "#c084fc", art: <path d="M6.3 2.5 4.7 13.5M11.3 2.5 9.7 13.5M2.8 5.8h11M2.2 10.2h11" /> },
  config: {
    color: "#2dd4bf",
    art: (
      <>
        <path d="M2 4.5h6M11.4 4.5H14M2 11.5h2.6M8 11.5h6" />
        <circle cx="9.7" cy="4.5" r="1.7" />
        <circle cx="6.3" cy="11.5" r="1.7" />
      </>
    ),
  },
  docker: {
    color: "#0ea5e9",
    art: (
      <path d="M1.5 8.5h13c-.3 3-2.4 5-6 5-4.3 0-6.7-1.7-7-5ZM3.5 8.5V6h2.5v2.5M6 6h2.5v2.5M8.5 6H11v2.5M6 6V3.5h2.5V6" />
    ),
  },
  env: {
    color: "#f59e0b",
    art: (
      <>
        <circle cx="5" cy="11" r="2.8" />
        <path d="m7 9 6.5-6.5M10.5 5.5l2 2M12.5 3.5l1.5 1.5" />
      </>
    ),
  },
  git: {
    color: "#f87171",
    art: (
      <>
        <circle cx="4.5" cy="3.5" r="1.7" />
        <circle cx="4.5" cy="12.5" r="1.7" />
        <circle cx="11.5" cy="5.5" r="1.7" />
        <path d="M4.5 5.2v5.6M11.5 7.2c0 2.3-4 1.8-6.3 3.8" />
      </>
    ),
  },
  image: {
    color: "#34d399",
    art: (
      <>
        <rect x="1.8" y="2.5" width="12.4" height="11" rx="1.6" />
        <circle cx="5.5" cy="6" r="1.2" />
        <path d="m2.2 12 3.6-3.2 2.2 1.9 3-3.2 3.2 3.3" />
      </>
    ),
  },
  video: {
    color: "#f472b6",
    art: (
      <>
        <rect x="1.8" y="2.8" width="12.4" height="10.4" rx="1.6" />
        <path d="M6.6 5.7 10.6 8l-4 2.3V5.7Z" fill="currentColor" fillOpacity="0.25" />
      </>
    ),
  },
  shell: {
    color: "#4ade80",
    art: (
      <>
        <rect x="1.5" y="2.5" width="13" height="11" rx="1.6" />
        <path d="m4.2 5.8 2.3 2.2-2.3 2.2M8.3 10.5h3.2" />
      </>
    ),
  },
  document: {
    color: "#84968f",
    art: <path d="M9.2 1.8H4.6c-.7 0-1.2.5-1.2 1.2v10c0 .7.5 1.2 1.2 1.2h6.8c.7 0 1.2-.5 1.2-1.2V5.2L9.2 1.8ZM9.2 1.8v3.4h3.4M5.8 8.5h4.4M5.8 11h3" />,
  },
};

/** The square behind a two-letter icon. */
function Tile() {
  return <rect x="1.5" y="1.5" width="13" height="13" rx="2.5" fill="currentColor" fillOpacity="0.14" strokeOpacity="0.45" />;
}

const FOLDER_COLOR = "#8fb0a4";

interface Props {
  name: string;
  isDir?: boolean;
  /** Whether a folder is expanded. */
  open?: boolean;
}

/** Decorative: the name always stands next to it. */
export const FileIcon = memo(function FileIcon({ name, isDir = false, open = false }: Props) {
  const { color, art } = isDir ? { color: FOLDER_COLOR, art: <Folder open={open} /> } : ICONS[fileKind(name)];
  return (
    <svg
      aria-hidden
      viewBox="0 0 16 16"
      width="15"
      height="15"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.2"
      strokeLinecap="round"
      strokeLinejoin="round"
      className="shrink-0"
      style={{ color }}
    >
      {art}
    </svg>
  );
});

function Folder({ open }: { open: boolean }) {
  return open ? (
    <>
      <path d="M1.8 12.5v-8.3c0-.7.5-1.2 1.2-1.2h3.2l1.6 1.8h4.7c.7 0 1.2.5 1.2 1.2v1" />
      <path fill="currentColor" fillOpacity="0.18" d="M1.8 13 3.6 7.8c.2-.5.6-.8 1.1-.8h9.8l-1.8 5.2c-.2.5-.6.8-1.1.8H1.8Z" />
    </>
  ) : (
    <path
      fill="currentColor"
      fillOpacity="0.18"
      d="M1.8 4.2c0-.7.5-1.2 1.2-1.2h3.2l1.6 1.8H13c.7 0 1.2.5 1.2 1.2v5.8c0 .7-.5 1.2-1.2 1.2H3c-.7 0-1.2-.5-1.2-1.2V4.2Z"
    />
  );
}
