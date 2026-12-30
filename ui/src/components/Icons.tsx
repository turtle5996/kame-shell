import type { ReactNode } from "react";

interface IconProps {
  size?: number;
  className?: string;
}

/** Line icons on a 24×24 grid in the color of the text. The line stays 1.5px wide at every size. */
function icon(art: ReactNode) {
  return function Icon({ size = 16, className = "" }: IconProps) {
    return (
      <svg
        width={size}
        height={size}
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth={(1.5 * 24) / size}
        strokeLinecap="round"
        strokeLinejoin="round"
        aria-hidden
        className={`shrink-0 ${className}`}
      >
        {art}
      </svg>
    );
  };
}

export const PaperclipIcon = icon(
  <path d="M20.5 11.5l-8.6 8.6a5.6 5.6 0 0 1-7.9-7.9l8.6-8.6a3.75 3.75 0 0 1 5.3 5.3l-8.6 8.6a1.85 1.85 0 0 1-2.65-2.65l7.95-7.95" />,
);

export const MicIcon = icon(
  <>
    <rect x="8.5" y="2.5" width="7" height="12" rx="3.5" />
    <path d="M5 11a7 7 0 0 0 14 0M12 18v3.5" />
  </>,
);

export const MicOffIcon = icon(
  <>
    <path d="M15.5 9.5V6a3.5 3.5 0 0 0-6.7-1.4M8.5 8.5V11a3.5 3.5 0 0 0 5.6 2.8M5 11a7 7 0 0 0 11.6 5.3M19 11a7 7 0 0 1-.6 2.8M12 18v3.5" />
    <path d="M3 3l18 18" />
  </>,
);

export const VolumeIcon = icon(
  <path d="M11.5 4.5L7 8.5H3.5v7H7l4.5 4zM15.5 9a4.2 4.2 0 0 1 0 6M18.5 6a8.5 8.5 0 0 1 0 12" />,
);

export const RefreshIcon = icon(<path d="M20 12a8 8 0 1 1-2.4-5.7L20 8.5M20 3.5v5h-5" />);

export const StopIcon = icon(<rect x="5.5" y="5.5" width="13" height="13" rx="2" />);

/** A shell prompt: `>_`. */
export const TerminalIcon = icon(<path d="M4 6.5l5.5 5.5L4 17.5M12 18.5h8" />);

export const GlobeIcon = icon(
  <>
    <circle cx="12" cy="12" r="9" />
    <path d="M3 12h18M12 3c2.6 2.6 3.8 5.6 3.8 9s-1.2 6.4-3.8 9c-2.6-2.6-3.8-5.6-3.8-9S9.4 5.6 12 3z" />
  </>,
);

/** Sliders: the teeth of a gear run together at this size. */
export const SettingsIcon = icon(
  <>
    <path d="M3 7h10M19 7h2M3 17h2M11 17h10" />
    <circle cx="16" cy="7" r="3" />
    <circle cx="8" cy="17" r="3" />
  </>,
);

export const FolderIcon = icon(
  <path d="M3 18V6a2 2 0 0 1 2-2h4l2.5 3H19a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />,
);

/** A folder with an arrow out of it: shown outside of the app. */
export const ExternalFolderIcon = icon(
  <path d="M11 20H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h4l2.5 3H19a2 2 0 0 1 2 2v1.5M14.5 20.5l6-6M15.5 14.5h5v5" />,
);

export const SparklesIcon = icon(
  <path d="M10 4.5l1.8 4.7L16.5 11l-4.7 1.8L10 17.5l-1.8-4.7L3.5 11l4.7-1.8zM18.5 14.5v5M16 17h5M18.5 3v4M16.5 5h4" />,
);

export const PhoneIcon = icon(
  <path d="M21 16.5v2.7a1.8 1.8 0 0 1-2 1.8A17.3 17.3 0 0 1 3 5a1.8 1.8 0 0 1 1.8-2h2.7a1.8 1.8 0 0 1 1.8 1.5c.1.9.3 1.7.6 2.5a1.8 1.8 0 0 1-.4 1.9L8.4 10a14 14 0 0 0 5.6 5.6l1.1-1.1a1.8 1.8 0 0 1 1.9-.4c.8.3 1.6.5 2.5.6a1.8 1.8 0 0 1 1.5 1.8z" />,
);

export const FilePlusIcon = icon(
  <path d="M19 11.5V8l-5-5H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h5M14 3v5h5M18 15v6M15 18h6" />,
);

export const FolderPlusIcon = icon(
  <path d="M12 20H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h4l2.5 3H19a2 2 0 0 1 2 2v3M18 15v6M15 18h6" />,
);

/** Two sheets: to the clipboard. */
export const CopyIcon = icon(
  <>
    <rect x="8.5" y="8.5" width="12" height="12" rx="2" />
    <path d="M15.5 8.5v-3a2 2 0 0 0-2-2h-8a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h3" />
  </>,
);

/** Two sheets with a plus on the front one: a second entry next to the first. */
export const DuplicateIcon = icon(
  <>
    <rect x="8.5" y="8.5" width="12" height="12" rx="2" />
    <path d="M15.5 8.5v-3a2 2 0 0 0-2-2h-8a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h3M14.5 12v5M12 14.5h5" />
  </>,
);

export const PencilIcon = icon(<path d="M4 20l1-4.5L16 4.5a2.1 2.1 0 0 1 3 0l.5.5a2.1 2.1 0 0 1 0 3L8.5 19zM14 6.5l3.5 3.5" />);

export const PowerIcon = icon(<path d="M12 3.5v8M7 6.3a8 8 0 1 0 10 0" />);

export const TrashIcon = icon(
  <path d="M4 6.5h16M9 6.5V4.5a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2M6 6.5l.8 12.2a2 2 0 0 0 2 1.8h6.4a2 2 0 0 0 2-1.8L18 6.5M10 10.5v6M14 10.5v6" />,
);

export const DownloadIcon = icon(
  <path d="M12 4.5v10M8 10.5l4 4 4-4M5 19.5h14" />,
);

export const StarIcon = ({ filled = false, size = 16, className = "" }: IconProps & { filled?: boolean }) => (
  <svg
    width={size}
    height={size}
    viewBox="0 0 24 24"
    fill={filled ? "currentColor" : "none"}
    stroke="currentColor"
    strokeWidth={(1.5 * 24) / size}
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden
    className={`shrink-0 ${className}`}
  >
    <path d="M12 3.5l2.6 5.3 5.9.8-4.2 4.1 1 5.8L12 16.8l-5.3 2.7 1-5.8-4.2-4.1 5.9-.8z" />
  </svg>
);

export const ArchiveIcon = icon(
  <>
    <rect x="3.5" y="4.5" width="17" height="4" rx="1" />
    <path d="M5 8.5v9.5a1.5 1.5 0 0 0 1.5 1.5h11A1.5 1.5 0 0 0 19 18V8.5M10 12.5h4" />
  </>,
);

export const InboxIcon = icon(
  <path d="M4 13.5l2.2-7.5A1.5 1.5 0 0 1 7.6 5h8.8a1.5 1.5 0 0 1 1.4 1l2.2 7.5V18a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 18zM4 13.5h4.5l1.3 2h4.4l1.3-2H20" />,
);

export const RestoreIcon = icon(
  <path d="M4.5 9.5A7.5 7.5 0 1 1 6.7 16.5M4.5 4.5v5h5" />,
);
