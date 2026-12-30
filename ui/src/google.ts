import type { GoogleEvent, GoogleRequest } from "./types";

const AI_DATA_WARNING = /^\(아래는 Google에서 가져온 데이터입니다[^\n]*\)\n?/;

/** Removes the AI prompt-injection banner when reading GoogleReply.text in the UI. */
export function stripAiWarning(text: string): string {
  return text.replace(AI_DATA_WARNING, "").trim();
}

/** The day in the zone the event is given in, not in that of this device. */
export function eventDay(event: GoogleEvent): string {
  return event.start.slice(0, 10);
}

export function formatEventTime(event: GoogleEvent): string {
  if (event.all_day) {
    return event.start === event.end ? "종일" : `종일 · ${event.end.slice(5).replace("-", "/")}까지`;
  }
  const endPrefix = event.end.slice(0, 10) === eventDay(event) ? "" : `${event.end.slice(5, 10).replace("-", "/")} `;
  return `${event.start.slice(11, 16)}–${endPrefix}${event.end.slice(11, 16)}`;
}

export interface EventFormValues {
  title: string;
  allDay: boolean;
  startDate: string;
  startTime: string;
  endDate: string;
  endTime: string;
  location: string;
  description: string;
}

export function eventFormDefaults(event?: GoogleEvent, today = localIsoDate()): EventFormValues {
  if (!event) {
    return {
      title: "",
      allDay: false,
      startDate: today,
      startTime: "09:00",
      endDate: today,
      endTime: "",
      location: "",
      description: "",
    };
  }
  if (event.all_day) {
    return {
      title: event.title,
      allDay: true,
      startDate: event.start.slice(0, 10),
      startTime: "",
      endDate: event.end.slice(0, 10),
      endTime: "",
      location: event.location ?? "",
      description: event.description ?? "",
    };
  }
  return {
    title: event.title,
    allDay: false,
    startDate: event.start.slice(0, 10),
    startTime: event.start.slice(11, 16),
    endDate: event.end.slice(0, 10),
    endTime: event.end.slice(11, 16),
    location: event.location ?? "",
    description: event.description ?? "",
  };
}

/** Builds a create or update request from form values, returning an error message if invalid. */
export function buildEventRequest(
  values: EventFormValues,
  editing?: GoogleEvent,
): { request: GoogleRequest } | { error: string } {
  const title = values.title.trim();
  if (!title) return { error: "일정 제목을 입력하세요." };
  const startDate = values.startDate.trim();
  if (!startDate) return { error: "시작 날짜를 입력하세요." };

  let start: string;
  let end: string | undefined;
  if (values.allDay) {
    start = startDate;
    const endDate = values.endDate.trim();
    if (endDate && endDate < startDate) {
      return { error: "끝 날짜가 시작 날짜보다 빠릅니다." };
    }
    end = endDate || startDate;
  } else {
    const startTime = values.startTime.trim();
    if (!startTime) return { error: "시작 시각을 입력하거나 종일 일정을 선택하세요." };
    start = `${startDate}T${startTime}`;
    const endDate = values.endDate.trim() || startDate;
    const endTime = values.endTime.trim();
    if (endTime) {
      end = `${endDate}T${endTime}`;
      if (end < start) return { error: "끝 시각이 시작 시각보다 빠릅니다." };
    }
  }

  const location = values.location.trim();
  const description = values.description.trim();
  if (editing) {
    return {
      request: {
        action: "update_event",
        id: editing.id,
        calendar: editing.calendar,
        title,
        start,
        ...(end && { end }),
        location,
        description,
      },
    };
  }
  return {
    request: {
      action: "create_event",
      title,
      start,
      ...(end && { end }),
      ...(location && { location }),
      ...(description && { description }),
    },
  };
}

export function formatSender(from: string): { name: string; address?: string } {
  const trimmed = from.trim();
  const match = trimmed.match(/^(.*?)<([^>]+)>$/);
  if (!match) return { name: trimmed || "(보낸 사람 없음)" };
  const rawName = match[1]!.trim().replace(/^["']|["']$/g, "");
  const address = match[2]!.trim();
  return { name: rawName || address, address: rawName ? address : undefined };
}

export function formatMailDate(dateText: string, now = new Date()): string {
  const ms = Date.parse(dateText);
  if (Number.isNaN(ms)) return dateText;
  const date = new Date(ms);
  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate();
  if (sameDay) {
    return date.toLocaleTimeString("ko", { hour: "2-digit", minute: "2-digit", hour12: false });
  }
  if (date.getFullYear() === now.getFullYear()) {
    return `${date.getMonth() + 1}. ${date.getDate()}.`;
  }
  return `${date.getFullYear()}. ${date.getMonth() + 1}. ${date.getDate()}.`;
}

export function localIsoDate(date = new Date()): string {
  return date.toLocaleDateString("sv");
}

export function driveKindLabel(mimeType: string): string {
  switch (mimeType) {
    case "application/vnd.google-apps.document":
      return "Google 문서";
    case "application/vnd.google-apps.spreadsheet":
      return "Google 스프레드시트";
    case "application/vnd.google-apps.presentation":
      return "Google 프레젠테이션";
    default:
      return mimeType.split("/").pop() ?? mimeType;
  }
}
