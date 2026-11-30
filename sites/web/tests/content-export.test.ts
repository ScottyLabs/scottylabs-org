// Tests for the rules and words of the portal's Content export screen (src/lib/portal/content-export.ts). Run from sites/web with `deno test -A tests/`.
// The type-aware linter cannot see Deno's globals or node:assert's types, so calls on them read as untyped here.
/* oxlint-disable typescript/no-unsafe-call, typescript/no-unsafe-member-access */

import assert from "node:assert/strict";
import type { ExportEstimateResponse, ExportStatus } from "../src/lib/api/types.ts";
import {
  PASSWORD_MAX,
  PASSWORD_MIN,
  auditDescription,
  characterCount,
  confirmLines,
  estimatedSize,
  formatSize,
  includedLines,
  mediaDescription,
  passwordProblems,
  progressPercent,
  progressText,
  suggestPassword,
} from "../src/lib/portal/content-export.ts";

const estimate: ExportEstimateResponse = {
  counts: {
    projects: 15,
    committeePages: 7,
    announcements: 6,
    approvals: 1,
    people: 5,
    roles: 4,
    governance: 0,
    publicSections: 3,
    media: 2,
    mediaFiles: 2,
    feedback: 3,
    feedbackEntries: 4,
    feedbackScreenshotFiles: 1,
    auditEntries: 1204,
  },
  dataBytes: 72_669,
  auditBytes: 655_360,
  mediaBytes: 931_320,
  sizes: [
    { includeMedia: false, includeAudit: false, bytes: 16_474 },
    { includeMedia: true, includeAudit: false, bytes: 948_528 },
    { includeMedia: false, includeAudit: true, bytes: 17_130 },
    { includeMedia: true, includeAudit: true, bytes: 949_180 },
  ],
  current: null,
};

function building(bytesWritten: number | null): ExportStatus {
  return {
    id: "8d7f6a7e-0000-4000-8000-000000000000",
    state: "building",
    options: { includeMedia: true, includeAudit: false },
    startedAt: "2026-11-29T15:00:00Z",
    bytesWritten,
    bytes: null,
    expiresAt: null,
    failure: null,
    downloadUrl: null,
  };
}

Deno.test("suggested passwords are long, random and easy to read", () => {
  const seen = new Set<string>();
  for (let i = 0; i < 200; i += 1) {
    const password = suggestPassword();
    assert.match(password, /^[a-zA-Z2-9]{5}(-[a-zA-Z2-9]{5}){4}$/u);
    assert.doesNotMatch(password, /[01OolI]/u);
    assert.ok(characterCount(password) >= 20);
    seen.add(password);
  }
  assert.equal(seen.size, 200);
});

Deno.test("suggested passwords draw again rather than favor some characters", () => {
  // Bytes past the last whole run of the alphabet are skipped; the rest map in order.
  let call = 0;
  const password = suggestPassword((bytes) => {
    call += 1;
    bytes.fill(call === 1 ? 255 : 0);
    return bytes;
  });
  assert.equal(call, 2);
  assert.equal(password, "aaaaa-aaaaa-aaaaa-aaaaa-aaaaa");
});

Deno.test("passwords are checked by length only, counted as the service counts", () => {
  assert.equal(PASSWORD_MIN, 12);
  assert.equal(PASSWORD_MAX, 1024);
  assert.deepEqual(passwordProblems("", ""), {
    password: "Choose a password for the export.",
    confirm: null,
  });
  assert.equal(
    passwordProblems("short pass1", "short pass1").password,
    "Use a password of at least 12 characters.",
  );
  // Twelve characters that are more than twelve UTF-16 units still count as twelve.
  const emoji = "\u{1F512}".repeat(12);
  assert.equal(characterCount(emoji), 12);
  assert.deepEqual(passwordProblems(emoji, emoji), { password: null, confirm: null });
  assert.equal(
    passwordProblems("x".repeat(1025), "").password,
    "Use a password of 1,024 characters or fewer.",
  );
  assert.deepEqual(passwordProblems("aaaaaaaaaaaa", "aaaaaaaaaaaa"), {
    password: null,
    confirm: null,
  });
  assert.equal(passwordProblems("aaaaaaaaaaaa", "").confirm, "Enter the password again.");
  assert.equal(
    passwordProblems("aaaaaaaaaaaa", "aaaaaaaaaaab").confirm,
    "The passwords don\u2019t match. Enter the same one twice.",
  );
});

Deno.test("sizes read as people say them", () => {
  assert.equal(formatSize(10), "1 KB");
  assert.equal(formatSize(16_474), "16 KB");
  assert.equal(formatSize(948_528), "926 KB");
  assert.equal(formatSize(1_500_000), "1.4 MB");
  assert.equal(formatSize(19_000_000), "18 MB");
  assert.equal(formatSize(2_300_000_000), "2.1 GB");
});

Deno.test("the estimate follows the options", () => {
  assert.equal(estimatedSize(estimate, { includeMedia: false, includeAudit: false }), 16_474);
  assert.equal(estimatedSize(estimate, { includeMedia: true, includeAudit: true }), 949_180);
  assert.equal(mediaDescription(estimate), "2 images and 1 feedback screenshot, 909 KB");
  assert.equal(auditDescription(estimate), "1,204 entries, 640 KB before compression");
  assert.equal(
    mediaDescription({
      ...estimate,
      counts: { ...estimate.counts, media: 0, feedbackScreenshotFiles: 0 },
    }),
    "No images have been uploaded yet.",
  );
});

Deno.test("the confirmation lists what the export holds", () => {
  assert.deepEqual(includedLines(estimate.counts), [
    "15 projects, with drafts, published and archived versions",
    "7 committee pages, drafts and published",
    "6 ticker announcements and 1 approval",
    "5 people and their 4 roles",
    "Governance opt-outs and heads, and the public site switches",
    "Details of 2 uploaded images",
    "3 pieces of feedback sent from the portal, with 4 replies and status changes",
  ]);
  const both = confirmLines(estimate, { includeMedia: true, includeAudit: true });
  assert.equal(both.at(-2), "The files of 2 uploaded images and 1 feedback screenshot (909 KB)");
  assert.equal(both.at(-1), "The audit log (1,204 entries)");
  assert.equal(confirmLines(estimate, { includeMedia: false, includeAudit: false }).length, 7);
  const none = { ...estimate.counts, feedback: 0 };
  assert.equal(includedLines(none).at(-1), "No feedback sent from the portal yet");
});

Deno.test("progress never claims to be done before the export is ready", () => {
  assert.equal(progressPercent(building(0), 1000), null);
  assert.equal(progressPercent(building(null), 1000), null);
  assert.equal(progressPercent(building(1), 1000), 1);
  assert.equal(progressPercent(building(500), 1000), 50);
  assert.equal(progressPercent(building(5000), 1000), 99);
  assert.equal(progressPercent(building(500), 0), null);
  assert.equal(progressPercent({ ...building(500), state: "ready" }, 1000), null);
  assert.equal(progressText(building(0), 1000), "Reading the site\u2019s content\u2026");
  assert.equal(progressText(building(2_000_000), 19_000_000), "1.9 MB of about 18 MB written");
  assert.equal(progressText(building(2048), 0), "2 KB written");
});
