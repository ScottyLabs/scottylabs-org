// Rules and words for feedback sent from the portal: bug reports, feature requests and comments (services/site/src/routes/feedback.rs). The service checks everything again; this helps people get it right the first time and describes what is attached. Kept free of Svelte so it can be tested.

import type { FeedbackContext, FeedbackKind, FeedbackSize, FeedbackStatus } from "../api/types.ts";
import { characterCount } from "./content-export.ts";
import { formatAbsolute } from "./dates.ts";
import { isRecord } from "./kept-changes.ts";
import { FEEDBACK_ROOT } from "./paths.ts";

/** My feedback, and for admins the inbox. Open to everyone signed in, with or without a role. */
export const FEEDBACK_PATH = FEEDBACK_ROOT;

/** The page of one item. */
export function feedbackPath(id: string): string {
  return `${FEEDBACK_PATH}${encodeURIComponent(id)}/`;
}

/** Where admins triage: everyone's feedback that is still new. */
export const FEEDBACK_INBOX_PATH = `${FEEDBACK_PATH}?view=all&status=new`;

/** The service's limits, in characters (code points). */
export const MAX_TITLE_CHARS = 120;
export const MAX_TEXT_CHARS = 4000;
/** Screenshots the service takes: the bytes decide, these only help pick a file. */
export const MAX_SCREENSHOT_BYTES = 5 * 1024 * 1024;
export const SCREENSHOT_TYPES = ["image/png", "image/jpeg", "image/webp"] as const;
export const SCREENSHOT_ACCEPT = SCREENSHOT_TYPES.join(",");

/** What the toast says once feedback is sent. */
export const SENT_MESSAGE = "Thanks, we got it. You can follow it in My feedback.";

export const FEEDBACK_KINDS: readonly FeedbackKind[] = ["bug", "feature", "comment"];

export interface KindCopy {
  /** The card in the dialog: "Report a bug". */
  action: string;
  /** Under it. */
  summary: string;
  /** In lists: "Bug report". */
  label: string;
  titlePlaceholder: string;
  descriptionLabel: string;
  descriptionHelp: string;
  /** When the description is empty. */
  descriptionMissing: string;
  /** The send button. */
  send: string;
}

export const KIND_COPY: Record<FeedbackKind, KindCopy> = {
  bug: {
    action: "Report a bug",
    summary: "Something isn\u2019t working? Tell us what happened and what you expected.",
    label: "Bug report",
    titlePlaceholder: "For example: Saving a project does nothing",
    descriptionLabel: "What happened, and what did you expect?",
    descriptionHelp: "The steps you took, what you saw, and what should have happened.",
    descriptionMissing: "Tell us what happened and what you expected.",
    send: "Send report",
  },
  feature: {
    action: "Request a feature",
    summary: "Missing something? Tell us what would make your work in the portal easier.",
    label: "Feature request",
    titlePlaceholder: "For example: Schedule announcements ahead of time",
    descriptionLabel: "What would you like, and what would it help you do?",
    descriptionHelp: "Say what you do today and how this would change it.",
    descriptionMissing: "Tell us what you would like and what it would help you do.",
    send: "Send request",
  },
  comment: {
    action: "Leave a comment",
    summary: "Anything else about the portal: what works, what\u2019s confusing, or a question.",
    label: "Comment",
    titlePlaceholder: "For example: The new overview is great",
    descriptionLabel: "Your comment",
    descriptionHelp: "Write as much or as little as you like.",
    descriptionMissing: "Write your comment.",
    send: "Send comment",
  },
};

export const STATUS_LABELS: Record<FeedbackStatus, string> = {
  new: "New",
  planned: "Planned",
  in_progress: "In progress",
  done: "Done",
  wont_do: "Won\u2019t do",
  withdrawn: "Withdrawn",
};

/** The dot beside each status; the same tones as the UI kit's StatusDot, named here so this file stays free of components. */
export type FeedbackTone = "success" | "warning" | "info" | "neutral";

export const STATUS_TONES: Record<FeedbackStatus, FeedbackTone> = {
  new: "info",
  planned: "warning",
  in_progress: "warning",
  done: "success",
  wont_do: "neutral",
  withdrawn: "neutral",
};

/** The statuses admins choose from, in order. Only the sender withdraws. */
export const ADMIN_STATUSES = ["new", "planned", "in_progress", "done", "wont_do"] as const;
export type AdminStatus = (typeof ADMIN_STATUSES)[number];

export function isAdminStatus(value: string): value is AdminStatus {
  return (ADMIN_STATUSES as readonly string[]).includes(value);
}

export function isFeedbackKind(value: unknown): value is FeedbackKind {
  return typeof value === "string" && (FEEDBACK_KINDS as readonly string[]).includes(value);
}

const ALL_STATUSES: readonly FeedbackStatus[] = [...ADMIN_STATUSES, "withdrawn"];

export function isFeedbackStatus(value: unknown): value is FeedbackStatus {
  return typeof value === "string" && (ALL_STATUSES as readonly string[]).includes(value);
}

/** What a status means for the person who sent it. */
export const STATUS_MEANINGS: Record<FeedbackStatus, string> = {
  new: "Nobody has looked at it yet.",
  planned: "The team plans to work on it.",
  in_progress: "Someone is working on it.",
  done: "It\u2019s fixed or added.",
  wont_do: "The team decided not to do it.",
  withdrawn: "You withdrew it.",
};

// ---------------------------------------------------------------------------
// Filters on the list

export type FeedbackView = "mine" | "all";

export interface FeedbackFilters {
  view: FeedbackView;
  kind: FeedbackKind | null;
  status: FeedbackStatus | null;
}

/** The filters in the address, ignoring anything that is not one. Only admins may see everyone's. */
export function filtersFrom(
  params: Pick<URLSearchParams, "get">,
  canTriage: boolean,
): FeedbackFilters {
  const kind = params.get("kind");
  const status = params.get("status");
  return {
    // Admins start in the inbox; ?view=mine shows only their own.
    view: canTriage && params.get("view") !== "mine" ? "all" : "mine",
    kind: isFeedbackKind(kind) ? kind : null,
    status: isFeedbackStatus(status) ? status : null,
  };
}

export const KIND_FILTERS = [
  { value: "all", label: "All kinds" },
  { value: "bug", label: "Bug reports" },
  { value: "feature", label: "Feature requests" },
  { value: "comment", label: "Comments" },
] as const;

export const STATUS_FILTERS = [
  { value: "all", label: "Any status" },
  ...ALL_STATUSES.map((status) => ({ value: status, label: STATUS_LABELS[status] })),
];

/** "3 items", for screen readers after a filter changes. */
export function itemCount(count: number): string {
  return `${count.toLocaleString("en-US")} ${count === 1 ? "item" : "items"}`;
}

// ---------------------------------------------------------------------------
// What is attached

/** The browser and system, from the user agent: "Chrome 142" and "macOS". Null when unknown. */
export function describeUserAgent(userAgent: string): {
  browser: string | null;
  os: string | null;
} {
  return { browser: browserOf(userAgent), os: systemOf(userAgent) };
}

/** Most specific first: Edge, Opera and Samsung Internet also say Chrome; Chrome also says Safari. */
const BROWSERS: readonly (readonly [RegExp, string])[] = [
  [/\bEdg(?:e|A|iOS)?\/(\d+)/u, "Edge"],
  [/\bOPR\/(\d+)/u, "Opera"],
  [/\bSamsungBrowser\/(\d+)/u, "Samsung Internet"],
  [/\b(?:Firefox|FxiOS)\/(\d+)/u, "Firefox"],
  [/\b(?:Chrome|CriOS)\/(\d+)/u, "Chrome"],
  [/\bVersion\/(\d+)[\d.]*(?: Mobile\/\w+)? Safari\//u, "Safari"],
];

function browserOf(userAgent: string): string | null {
  for (const [pattern, name] of BROWSERS) {
    const match = pattern.exec(userAgent);
    if (match !== null) return `${name} ${match[1] ?? ""}`.trim();
  }
  return null;
}

function systemOf(userAgent: string): string | null {
  const apple = /\b(?:iPhone|iPad|iPod)\b.*?\bOS (\d+)[_.](\d+)/u.exec(userAgent);
  if (apple !== null) return `iOS ${apple[1] ?? ""}.${apple[2] ?? ""}`;
  const android = /\bAndroid (\d+(?:\.\d+)?)/u.exec(userAgent);
  if (android !== null) return `Android ${android[1] ?? ""}`;
  if (/\bWindows NT\b/u.test(userAgent)) return "Windows";
  if (/\bCrOS\b/u.test(userAgent)) return "ChromeOS";
  if (/\bMac OS X\b|\bMacintosh\b/u.test(userAgent)) return "macOS";
  if (/\bLinux\b/u.test(userAgent)) return "Linux";
  return null;
}

/** "1512 \u00D7 982", with the multiplication sign. */
export function describeSize(size: FeedbackSize): string {
  return `${size.width.toString()} \u00D7 ${size.height.toString()}`;
}

/**
 * The site build, as people read it. SvelteKit names a build after the time it was made, in
 * milliseconds; anything else shows as it is.
 */
export function describeBuild(build: string, now: Date = new Date()): string {
  if (/^\d{12,14}$/u.test(build)) {
    const made = new Date(Number(build));
    if (!Number.isNaN(made.getTime())) return `Built ${formatAbsolute(made, now)}`;
  }
  return build;
}

/** The path of a page, never its query string or fragment, which can hold searches or tokens. */
export function pagePath(pathname: string): string | null {
  const path = pathname.split(/[?#]/u)[0]?.trim() ?? "";
  return path.startsWith("/") && !path.startsWith("//") ? path : null;
}

/** Everything that could be attached, read when the dialog opens. */
export interface CapturedContext {
  page: string | null;
  browser: string | null;
  os: string | null;
  screen: FeedbackSize | null;
  window: FeedbackSize | null;
  build: string | null;
}

export interface CaptureSource {
  pathname: string;
  userAgent: string;
  screen: { width: number; height: number } | null;
  window: { width: number; height: number } | null;
  build: string | null;
}

function wholeSize(value: { width: number; height: number } | null): FeedbackSize | null {
  if (value === null) return null;
  const width = Math.round(value.width);
  const height = Math.round(value.height);
  return width > 0 && height > 0 ? { width, height } : null;
}

export function captureContext(source: CaptureSource): CapturedContext {
  const { browser, os } = describeUserAgent(source.userAgent);
  const build = source.build?.trim() ?? "";
  return {
    page: pagePath(source.pathname),
    browser,
    os,
    screen: wholeSize(source.screen),
    window: wholeSize(source.window),
    build: build === "" ? null : build.slice(0, 80),
  };
}

/** The groups the sender may untick, each one checkbox. */
export type AttachGroup = "page" | "device" | "sizes" | "build";

export const ATTACH_GROUPS: readonly AttachGroup[] = ["page", "device", "sizes", "build"];

export type AttachChoices = Record<AttachGroup, boolean>;

export const ATTACH_EVERYTHING: AttachChoices = {
  page: true,
  device: true,
  sizes: true,
  build: true,
};

export interface AttachLine {
  group: AttachGroup;
  label: string;
  value: string;
}

/** What each checkbox attaches, with its value; groups with nothing to attach are left out. */
export function attachLines(captured: CapturedContext, now: Date = new Date()): AttachLine[] {
  const lines: AttachLine[] = [];
  if (captured.page !== null) {
    lines.push({ group: "page", label: "The page you\u2019re on", value: captured.page });
  }
  const device = [captured.browser, captured.os].filter((part) => part !== null);
  if (device.length > 0) {
    lines.push({ group: "device", label: "Your browser and system", value: device.join(" on ") });
  }
  const sizes = [
    captured.screen === null ? null : `Screen ${describeSize(captured.screen)}`,
    captured.window === null ? null : `window ${describeSize(captured.window)}`,
  ].filter((part) => part !== null);
  if (sizes.length > 0) {
    const text = sizes.join(", ");
    lines.push({
      group: "sizes",
      label: "Screen and window size",
      value: text.charAt(0).toUpperCase() + text.slice(1),
    });
  }
  if (captured.build !== null) {
    lines.push({
      group: "build",
      label: "Site version",
      value: describeBuild(captured.build, now),
    });
  }
  return lines;
}

/** What is sent: everything captured, less the groups the sender unticked. */
export function contextToSend(captured: CapturedContext, choices: AttachChoices): FeedbackContext {
  return {
    page: choices.page ? captured.page : null,
    browser: choices.device ? captured.browser : null,
    os: choices.device ? captured.os : null,
    screen: choices.sizes ? captured.screen : null,
    window: choices.sizes ? captured.window : null,
    build: choices.build ? captured.build : null,
  };
}

/** What an item had attached, for its page. Empty when nothing was. */
export function contextLines(
  context: FeedbackContext,
  now: Date = new Date(),
): { label: string; value: string; mono: boolean }[] {
  const lines: { label: string; value: string; mono: boolean }[] = [];
  if (context.page !== null) lines.push({ label: "Page", value: context.page, mono: true });
  if (context.browser !== null)
    lines.push({ label: "Browser", value: context.browser, mono: false });
  if (context.os !== null) lines.push({ label: "System", value: context.os, mono: false });
  if (context.screen !== null) {
    lines.push({ label: "Screen", value: describeSize(context.screen), mono: false });
  }
  if (context.window !== null) {
    lines.push({ label: "Window", value: describeSize(context.window), mono: false });
  }
  if (context.build !== null) {
    lines.push({ label: "Site version", value: describeBuild(context.build, now), mono: false });
  }
  return lines;
}

// ---------------------------------------------------------------------------
// The draft, and what is wrong with it

export interface FeedbackDraft {
  kind: FeedbackKind | null;
  title: string;
  description: string;
  attach: AttachChoices;
}

/** Kept in the tab under this key (kept-changes.ts), for its writer only. */
export const DRAFT_KEY = "feedback:draft";

export function emptyDraft(): FeedbackDraft {
  return { kind: null, title: "", description: "", attach: { ...ATTACH_EVERYTHING } };
}

/** True when there is nothing worth keeping. */
export function draftIsEmpty(draft: FeedbackDraft): boolean {
  return draft.kind === null && draft.title.trim() === "" && draft.description.trim() === "";
}

export function isDraft(value: unknown): value is FeedbackDraft {
  if (!isRecord(value) || !isRecord(value.attach)) return false;
  const { attach } = value;
  return (
    (value.kind === null || isFeedbackKind(value.kind)) &&
    typeof value.title === "string" &&
    typeof value.description === "string" &&
    ATTACH_GROUPS.every((group) => typeof attach[group] === "boolean")
  );
}

export type DraftField = "kind" | "title" | "description";

/** Each field's problem, in the order the form shows them. Empty when it can be sent. */
export function draftProblems(draft: FeedbackDraft): Partial<Record<DraftField, string>> {
  const problems: Partial<Record<DraftField, string>> = {};
  if (draft.kind === null) {
    problems.kind =
      "Choose what you\u2019re sending: a bug report, a feature request or a comment.";
  }
  const title = characterCount(draft.title.trim());
  if (title === 0) problems.title = "Add a title.";
  else if (title > MAX_TITLE_CHARS) {
    problems.title = `Keep the title to ${MAX_TITLE_CHARS.toString()} characters or fewer.`;
  }
  const description = characterCount(draft.description.trim());
  if (description === 0) {
    problems.description = KIND_COPY[draft.kind ?? "comment"].descriptionMissing;
  } else if (description > MAX_TEXT_CHARS) {
    problems.description = `Keep the description to 4,000 characters or fewer. It has ${description.toLocaleString("en-US")} now.`;
  }
  return problems;
}

/** Why a reply cannot be sent yet, or null. */
export function replyProblem(body: string): string | null {
  const length = characterCount(body.trim());
  if (length === 0) return "Write your reply first.";
  if (length > MAX_TEXT_CHARS) {
    return `Keep your reply to 4,000 characters or fewer. It has ${length.toLocaleString("en-US")} now.`;
  }
  return null;
}

const SCREENSHOT_EXTENSIONS = /\.(?:png|jpe?g|webp)$/iu;

/** "820 KB", "4.2 MB". */
export function formatBytes(bytes: number): string {
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024)).toString()} KB`;
  const megabytes = bytes / (1024 * 1024);
  return `${megabytes.toFixed(megabytes < 10 ? 1 : 0)} MB`;
}

/** Why a file cannot be attached as the screenshot, or null when it can. */
export function screenshotProblem(file: Pick<File, "name" | "size" | "type">): string | null {
  const typeOk =
    (SCREENSHOT_TYPES as readonly string[]).includes(file.type) ||
    (file.type === "" && SCREENSHOT_EXTENSIONS.test(file.name));
  if (!typeOk) return "Attach the screenshot as a PNG, JPEG or WebP image.";
  if (file.size === 0) return "That file is empty. Choose another screenshot.";
  if (file.size > MAX_SCREENSHOT_BYTES) {
    return `That image is ${formatBytes(file.size)}. Choose a screenshot of 5 MB or less, or crop it first.`;
  }
  return null;
}

/** "Thomas Kanz marked it Planned", "You withdrew it". */
export function statusChangeText(who: string, to: FeedbackStatus, mine: boolean): string {
  const actor = mine ? "You" : who;
  if (to === "withdrawn") return `${actor} withdrew it`;
  return `${actor} marked it ${STATUS_LABELS[to]}`;
}
