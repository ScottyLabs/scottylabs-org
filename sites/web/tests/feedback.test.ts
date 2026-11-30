// Tests for the rules and words of feedback sent from the portal (src/lib/portal/feedback.ts). Run from sites/web with `deno test tests/`.
// The type-aware linter cannot see Deno's globals or node:assert's types, so calls on them read as untyped here.
/* oxlint-disable typescript/no-unsafe-call, typescript/no-unsafe-member-access */

import assert from "node:assert/strict";
import {
  ATTACH_EVERYTHING,
  FEEDBACK_INBOX_PATH,
  attachLines,
  captureContext,
  contextLines,
  contextToSend,
  describeBuild,
  describeUserAgent,
  draftIsEmpty,
  draftProblems,
  emptyDraft,
  feedbackPath,
  filtersFrom,
  isDraft,
  pagePath,
  replyProblem,
  screenshotProblem,
  statusChangeText,
} from "../src/lib/portal/feedback.ts";

const NOW = new Date("2026-11-30T17:00:00Z");

const CHROME_MAC =
  "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Safari/537.36";
const SAFARI_IPHONE =
  "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1";
const EDGE_WINDOWS =
  "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Safari/537.36 Edg/142.0.0.0";
const FIREFOX_LINUX = "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0";
const CHROME_ANDROID =
  "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Mobile Safari/537.36";
const SAFARI_MAC =
  "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15";
const CHROME_IPAD =
  "Mozilla/5.0 (iPad; CPU OS 17_4 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/142.0.0.0 Mobile/15E148 Safari/604.1";

Deno.test("the browser and system are read from the user agent", () => {
  assert.deepEqual(describeUserAgent(CHROME_MAC), { browser: "Chrome 142", os: "macOS" });
  assert.deepEqual(describeUserAgent(SAFARI_IPHONE), { browser: "Safari 18", os: "iOS 18.1" });
  assert.deepEqual(describeUserAgent(EDGE_WINDOWS), { browser: "Edge 142", os: "Windows" });
  assert.deepEqual(describeUserAgent(FIREFOX_LINUX), { browser: "Firefox 140", os: "Linux" });
  assert.deepEqual(describeUserAgent(CHROME_ANDROID), { browser: "Chrome 142", os: "Android 14" });
  assert.deepEqual(describeUserAgent(SAFARI_MAC), { browser: "Safari 18", os: "macOS" });
  assert.deepEqual(describeUserAgent(CHROME_IPAD), { browser: "Chrome 142", os: "iOS 17.4" });
  assert.deepEqual(describeUserAgent("curl/8.0"), { browser: null, os: null });
});

Deno.test("only the path of the page is attached, never its query string", () => {
  assert.equal(pagePath("/portal/projects/"), "/portal/projects/");
  assert.equal(pagePath("/portal/projects/?q=secret#top"), "/portal/projects/");
  assert.equal(pagePath("//evil.example/"), null);
  assert.equal(pagePath("portal/"), null);
});

Deno.test("what is attached can be unticked group by group", () => {
  const captured = captureContext({
    pathname: "/portal/ticker/new/",
    userAgent: CHROME_MAC,
    screen: { width: 1512, height: 982 },
    window: { width: 1440.4, height: 860 },
    build: "1796054400000",
  });
  assert.deepEqual(captured, {
    page: "/portal/ticker/new/",
    browser: "Chrome 142",
    os: "macOS",
    screen: { width: 1512, height: 982 },
    window: { width: 1440, height: 860 },
    build: "1796054400000",
  });
  assert.deepEqual(attachLines(captured, NOW), [
    { group: "page", label: "The page you\u2019re on", value: "/portal/ticker/new/" },
    { group: "device", label: "Your browser and system", value: "Chrome 142 on macOS" },
    {
      group: "sizes",
      label: "Screen and window size",
      value: "Screen 1512 \u00D7 982, window 1440 \u00D7 860",
    },
    { group: "build", label: "Site version", value: "Built Mon, Nov 30, 11:00 AM" },
  ]);
  const sent = contextToSend(captured, { ...ATTACH_EVERYTHING, device: false, sizes: false });
  assert.deepEqual(sent, {
    page: "/portal/ticker/new/",
    browser: null,
    os: null,
    screen: null,
    window: null,
    build: "1796054400000",
  });
  // Nothing captured, nothing to untick.
  const empty = captureContext({
    pathname: "",
    userAgent: "",
    screen: null,
    window: null,
    build: "",
  });
  assert.deepEqual(attachLines(empty), []);
  assert.deepEqual(contextLines(contextToSend(empty, ATTACH_EVERYTHING)), []);
});

Deno.test("an item's page lists what was attached to it", () => {
  assert.deepEqual(
    contextLines(
      {
        page: "/portal/",
        browser: "Safari 18",
        os: null,
        screen: { width: 390, height: 844 },
        window: null,
        build: "preview-7",
      },
      NOW,
    ),
    [
      { label: "Page", value: "/portal/", mono: true },
      { label: "Browser", value: "Safari 18", mono: false },
      { label: "Screen", value: "390 \u00D7 844", mono: false },
      { label: "Site version", value: "preview-7", mono: false },
    ],
  );
  assert.equal(describeBuild("1796054400000", NOW), "Built Mon, Nov 30, 11:00 AM");
});

Deno.test("a draft is checked as the service checks it", () => {
  const draft = emptyDraft();
  assert.ok(draftIsEmpty(draft));
  assert.deepEqual(Object.keys(draftProblems(draft)), ["kind", "title", "description"]);
  const bug = { ...draft, kind: "bug" as const, title: "  Save does nothing ", description: "x" };
  assert.ok(!draftIsEmpty(bug));
  assert.deepEqual(draftProblems(bug), {});
  assert.equal(
    draftProblems({ ...bug, description: " " }).description,
    "Tell us what happened and what you expected.",
  );
  assert.equal(
    draftProblems({ ...bug, title: "t".repeat(121) }).title,
    "Keep the title to 120 characters or fewer.",
  );
  // Characters as the service counts them: an emoji is one.
  assert.deepEqual(draftProblems({ ...bug, title: "\u{1F600}".repeat(120) }), {});
  assert.equal(
    draftProblems({ ...bug, description: "d".repeat(4001) }).description,
    "Keep the description to 4,000 characters or fewer. It has 4,001 now.",
  );
  assert.equal(replyProblem("  "), "Write your reply first.");
  assert.equal(replyProblem("Thanks"), null);
});

Deno.test("only drafts shaped like a draft come back from the tab", () => {
  assert.ok(isDraft(emptyDraft()));
  assert.ok(isDraft({ ...emptyDraft(), kind: "feature", title: "Dark mode" }));
  assert.ok(!isDraft({ ...emptyDraft(), kind: "praise" }));
  assert.ok(!isDraft({ kind: null, title: "", description: "" }));
  assert.ok(!isDraft({ ...emptyDraft(), attach: { page: "yes" } }));
  assert.ok(!isDraft(null));
});

const file = (name: string, type: string, size: number) => ({ name, type, size });

Deno.test("screenshots must be images of 5 MB or less", () => {
  assert.equal(screenshotProblem(file("image.png", "image/png", 200_000)), null);
  assert.equal(screenshotProblem(file("shot.webp", "", 200_000)), null);
  assert.equal(
    screenshotProblem(file("shot.gif", "image/gif", 2000)),
    "Attach the screenshot as a PNG, JPEG or WebP image.",
  );
  assert.equal(
    screenshotProblem(file("huge.png", "image/png", 6.2 * 1024 * 1024)),
    "That image is 6.2 MB. Choose a screenshot of 5 MB or less, or crop it first.",
  );
  assert.equal(
    screenshotProblem(file("empty.png", "image/png", 0)),
    "That file is empty. Choose another screenshot.",
  );
});

Deno.test("the list's filters come from the address; admins start on everyone's, others see their own", () => {
  const params = new URLSearchParams("view=all&kind=bug&status=in_progress");
  assert.deepEqual(filtersFrom(params, true), { view: "all", kind: "bug", status: "in_progress" });
  assert.deepEqual(filtersFrom(params, false), {
    view: "mine",
    kind: "bug",
    status: "in_progress",
  });
  assert.deepEqual(filtersFrom(new URLSearchParams("view=mine"), true), {
    view: "mine",
    kind: null,
    status: null,
  });
  assert.deepEqual(filtersFrom(new URLSearchParams(""), false).view, "mine");
  assert.deepEqual(filtersFrom(new URLSearchParams("kind=praise&status=closed"), true), {
    view: "all",
    kind: null,
    status: null,
  });
  assert.equal(feedbackPath("0190e0a4"), "/portal/feedback/0190e0a4/");
  assert.equal(FEEDBACK_INBOX_PATH, "/portal/feedback/?view=all&status=new");
});

Deno.test("status changes read as sentences", () => {
  assert.equal(statusChangeText("Thomas Kanz", "planned", false), "Thomas Kanz marked it Planned");
  assert.equal(
    statusChangeText("Thomas Kanz", "wont_do", false),
    "Thomas Kanz marked it Won\u2019t do",
  );
  assert.equal(statusChangeText("Sara Chokshi", "withdrawn", true), "You withdrew it");
});
