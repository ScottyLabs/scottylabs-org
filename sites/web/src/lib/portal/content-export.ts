// Rules and words for the portal's Content export screen (/portal/export/), where admins download an encrypted copy of the site's content (services/site/src/export). The service checks everything again; this only helps the admin get it right the first time. Kept free of Svelte so it can be tested.

import type {
  ExportCounts,
  ExportEstimateResponse,
  ExportOptions,
  ExportStatus,
} from "../api/types.ts";

/** Where the screen lives. */
export const CONTENT_EXPORT_PATH = "/portal/export/";

/** The service's limits on the password, in characters. Length is the only rule. */
export const PASSWORD_MIN = 12;
export const PASSWORD_MAX = 1024;

/** Characters for suggested passwords, without the ones that look alike (0 O o, 1 l I). */
const ALPHABET = "abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const GROUPS = 5;
const GROUP_LENGTH = 5;

type RandomFill = (bytes: Uint8Array<ArrayBuffer>) => Uint8Array<ArrayBuffer>;

/**
 * A random password of five groups of five letters and digits, such as "k7Qmp-X2rv9-TbzLw-4nHc8-eRtYu"
 * (29 characters, about 145 bits), from the browser's cryptographic random numbers. Each byte
 * that would favor some characters is drawn again.
 */
export function suggestPassword(
  fill: RandomFill = (bytes) => crypto.getRandomValues(bytes),
): string {
  const usable = 256 - (256 % ALPHABET.length);
  const chars: string[] = [];
  while (chars.length < GROUPS * GROUP_LENGTH) {
    for (const byte of fill(new Uint8Array(64))) {
      if (byte >= usable) continue;
      chars.push(ALPHABET.charAt(byte % ALPHABET.length));
      if (chars.length === GROUPS * GROUP_LENGTH) break;
    }
  }
  const groups: string[] = [];
  for (let i = 0; i < GROUPS; i += 1) {
    groups.push(chars.slice(i * GROUP_LENGTH, (i + 1) * GROUP_LENGTH).join(""));
  }
  return groups.join("-");
}

/** Characters as the service counts them: code points (Rust's `chars()`), not UTF-16 units. */
export function characterCount(text: string): number {
  let characters = 0;
  for (let i = 0; i < text.length; characters += 1) {
    // A character past U+FFFF takes two UTF-16 units.
    i += (text.codePointAt(i) ?? 0) > 0xffff ? 2 : 1;
  }
  return characters;
}

export interface PasswordProblems {
  password: string | null;
  confirm: string | null;
}

/** What is wrong with the password and its confirmation, or nulls when they are fine. */
export function passwordProblems(password: string, confirm: string): PasswordProblems {
  const length = characterCount(password);
  let first: string | null = null;
  if (length === 0) first = "Choose a password for the export.";
  else if (length < PASSWORD_MIN) first = `Use a password of at least ${PASSWORD_MIN} characters.`;
  else if (length > PASSWORD_MAX) first = "Use a password of 1,024 characters or fewer.";
  let second: string | null = null;
  if (first === null) {
    if (confirm === "") second = "Enter the password again.";
    else if (confirm !== password)
      second = "The passwords don\u2019t match. Enter the same one twice.";
  }
  return { password: first, confirm: second };
}

/** "16 KB", "1.4 MB", "18 MB", "2.1 GB". */
export function formatSize(bytes: number): string {
  const kb = 1024;
  const mb = kb * 1024;
  const gb = mb * 1024;
  if (bytes < mb) return `${Math.max(1, Math.round(bytes / kb)).toString()} KB`;
  if (bytes < gb) {
    const megabytes = bytes / mb;
    return `${megabytes.toFixed(megabytes < 10 ? 1 : 0)} MB`;
  }
  return `${(bytes / gb).toFixed(1)} GB`;
}

/** The estimated download size for these options. */
export function estimatedSize(estimate: ExportEstimateResponse, options: ExportOptions): number {
  const match = estimate.sizes.find(
    (size) =>
      size.includeMedia === options.includeMedia && size.includeAudit === options.includeAudit,
  );
  return match?.bytes ?? 0;
}

function count(n: number, one: string, many: string): string {
  return `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;
}

/** What every export holds, one line each. */
export function includedLines(counts: ExportCounts): string[] {
  return [
    `${count(counts.projects, "project", "projects")}, with drafts, published and archived versions`,
    `${count(counts.committeePages, "committee page", "committee pages")}, drafts and published`,
    `${count(counts.announcements, "ticker announcement", "ticker announcements")} and ${count(counts.approvals, "approval", "approvals")}`,
    `${count(counts.people, "person", "people")} and their ${count(counts.roles, "role", "roles")}`,
    "Governance opt-outs and heads, and the public site switches",
    counts.media === 0
      ? "No uploaded images yet"
      : `Details of ${count(counts.media, "uploaded image", "uploaded images")}`,
    counts.feedback === 0
      ? "No feedback sent from the portal yet"
      : `${count(counts.feedback, "piece of feedback", "pieces of feedback")} sent from the portal, with ${count(counts.feedbackEntries, "reply or status change", "replies and status changes")}`,
  ];
}

/** "24 images and 2 feedback screenshots", what the images option adds, or "" when nothing. */
function imagesText(counts: ExportCounts): string {
  const parts: string[] = [];
  if (counts.media > 0) parts.push(count(counts.media, "image", "images"));
  if (counts.feedbackScreenshotFiles > 0) {
    parts.push(
      count(counts.feedbackScreenshotFiles, "feedback screenshot", "feedback screenshots"),
    );
  }
  return parts.join(" and ");
}

/** "24 images, 18 MB" for the images option, with feedback screenshots when there are any. */
export function mediaDescription(estimate: ExportEstimateResponse): string {
  const images = imagesText(estimate.counts);
  if (images === "") return "No images have been uploaded yet.";
  return `${images}, ${formatSize(estimate.mediaBytes)}`;
}

/** "1,204 entries, 640 KB" for the audit log option. */
export function auditDescription(estimate: ExportEstimateResponse): string {
  return `${count(estimate.counts.auditEntries, "entry", "entries")}, ${formatSize(estimate.auditBytes)} before compression`;
}

/** The lines the confirmation lists: the data, then the options that are on. */
export function confirmLines(estimate: ExportEstimateResponse, options: ExportOptions): string[] {
  const lines = includedLines(estimate.counts);
  if (options.includeMedia && estimate.counts.media > 0) {
    const screenshots = estimate.counts.feedbackScreenshotFiles;
    const also =
      screenshots > 0
        ? ` and ${count(screenshots, "feedback screenshot", "feedback screenshots")}`
        : "";
    lines.push(
      `The files of ${count(estimate.counts.media, "uploaded image", "uploaded images")}${also} (${formatSize(estimate.mediaBytes)})`,
    );
  } else if (options.includeMedia && estimate.counts.feedbackScreenshotFiles > 0) {
    lines.push(
      `${count(estimate.counts.feedbackScreenshotFiles, "feedback screenshot", "feedback screenshots")} (${formatSize(estimate.mediaBytes)})`,
    );
  }
  if (options.includeAudit) {
    lines.push(`The audit log (${count(estimate.counts.auditEntries, "entry", "entries")})`);
  }
  return lines;
}

/** How far along a building export is, from 1 to 99, or null when it cannot say yet. */
export function progressPercent(status: ExportStatus, estimatedBytes: number): number | null {
  const written = status.bytesWritten ?? 0;
  if (status.state !== "building" || written <= 0 || estimatedBytes <= 0) return null;
  return Math.max(1, Math.min(99, Math.floor((written / estimatedBytes) * 100)));
}

/** The line under "Preparing your export". */
export function progressText(status: ExportStatus, estimatedBytes: number): string {
  const written = status.bytesWritten ?? 0;
  if (written === 0) return "Reading the site\u2019s content\u2026";
  if (estimatedBytes <= 0) return `${formatSize(written)} written`;
  return `${formatSize(written)} of about ${formatSize(estimatedBytes)} written`;
}
