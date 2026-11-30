// Tests for the public site's launch switches in the browser (src/lib/site/sections.ts) and the CSS that applies them before the first paint (src/app.css). Run from sites/web with `deno test -A tests/`.
// The type-aware linter cannot see Deno's globals or node:assert's types, so calls on them read as untyped here.
/* oxlint-disable typescript/no-unsafe-call, typescript/no-unsafe-member-access, typescript/no-unsafe-assignment, typescript/no-unsafe-argument, typescript/no-unsafe-return */

import assert from "node:assert/strict";
import { PUBLIC_SECTIONS } from "../src/lib/api/types.ts";
import {
  LIVE_ATTRIBUTE,
  VIEWER_ATTRIBUTE,
  type SectionRoot,
  currentSections,
  liveWords,
  previewSectionOf,
  readSectionState,
  sectionOfPage,
  sectionPreviewed,
  sectionShown,
  sectionViewerFor,
  showsSection,
  writeLiveSections,
  writeSectionViewer,
} from "../src/lib/site/sections.ts";

/** An <html> element with these attributes. */
function root(
  attributes: Record<string, string> = {},
): SectionRoot & { attributes: Map<string, string> } {
  const map = new Map(Object.entries(attributes));
  return {
    attributes: map,
    getAttribute: (name) => map.get(name) ?? null,
    setAttribute: (name, value) => void map.set(name, value),
    removeAttribute: (name) => void map.delete(name),
  };
}

Deno.test("the state is read from the page's html element", () => {
  const state = readSectionState(root({ [LIVE_ATTRIBUTE]: "projects  ticker news" }));
  assert.deepEqual([...(state.live ?? [])], ["projects", "ticker"]);
  assert.equal(state.viewer, null);
  assert.equal(readSectionState(root({ [LIVE_ATTRIBUTE]: "" })).live?.size, 0);
  assert.equal(
    readSectionState(root({ [LIVE_ATTRIBUTE]: "", [VIEWER_ATTRIBUTE]: "admin" })).viewer,
    "admin",
  );
  assert.equal(
    readSectionState(root({ [LIVE_ATTRIBUTE]: "", [VIEWER_ATTRIBUTE]: "editor" })).viewer,
    "editor",
  );
  // Anything else is nobody in particular.
  assert.equal(
    readSectionState(root({ [LIVE_ATTRIBUTE]: "", [VIEWER_ATTRIBUTE]: "root" })).viewer,
    null,
  );
  // A page without the attribute (Vite in development) does not say.
  assert.equal(readSectionState(root()).live, null);
});

Deno.test("visitors see live sections, and people in the portal see every section", () => {
  const visitor = readSectionState(root({ [LIVE_ATTRIBUTE]: "ticker" }));
  assert.equal(sectionShown(visitor, "ticker"), true);
  assert.equal(sectionShown(visitor, "projects"), false);
  assert.equal(sectionShown(visitor, "committees"), false);
  assert.equal(sectionPreviewed(visitor, "projects"), false);

  const editor = readSectionState(
    root({ [LIVE_ATTRIBUTE]: "ticker", [VIEWER_ATTRIBUTE]: "editor" }),
  );
  assert.equal(sectionShown(editor, "projects"), true);
  assert.equal(sectionPreviewed(editor, "projects"), true);
  assert.equal(sectionPreviewed(editor, "ticker"), false);

  // Without the state, everything shows and nothing is a preview.
  const unknown = readSectionState(root());
  for (const section of PUBLIC_SECTIONS) {
    assert.equal(sectionShown(unknown, section), true, section);
    assert.equal(sectionPreviewed(unknown, section), false, section);
  }
});

Deno.test("outside a browser every section shows, so prerendered pages hold everything", () => {
  assert.equal("document" in globalThis, false);
  assert.deepEqual(currentSections(), { live: null, viewer: null });
  for (const section of PUBLIC_SECTIONS) assert.equal(showsSection(section), true, section);
  assert.equal(showsSection("projects", root({ [LIVE_ATTRIBUTE]: "committees" })), false);
  // Writing without a page does nothing.
  writeLiveSections(["projects"]);
  writeSectionViewer("admin");
});

Deno.test("pages belong to their section, and the home page's note is about the ticker", () => {
  for (const [path, section] of [
    ["/projects/", "projects"],
    ["/projects", "projects"],
    ["/projects/cmu-maps/", "projects"],
    ["/committees/", "committees"],
    ["/committees/tech/", "committees"],
    ["/", null],
    ["/projectsx/", null],
    ["/team/", null],
    ["/portal/projects/", null],
  ] as const) {
    assert.equal(sectionOfPage(path), section, path);
  }
  assert.equal(previewSectionOf("/"), "ticker");
  assert.equal(previewSectionOf("/projects/nova/"), "projects");
  assert.equal(previewSectionOf("/sponsors/"), null);
});

Deno.test("a change in the portal reaches the pages this tab opens next", () => {
  const html = root({ [LIVE_ATTRIBUTE]: "" });
  writeLiveSections(["ticker", "projects"], html);
  assert.equal(html.attributes.get(LIVE_ATTRIBUTE), "projects ticker");
  assert.equal(liveWords(new Set(["committees", "projects"] as const)), "projects committees");
  assert.equal(showsSection("projects", html), true);
  assert.equal(showsSection("committees", html), false);

  writeSectionViewer("editor", html);
  assert.equal(showsSection("committees", html), true);
  writeSectionViewer(null, html);
  assert.equal(html.attributes.has(VIEWER_ATTRIBUTE), false);
  assert.equal(showsSection("committees", html), false);
});

Deno.test("only people with a role see the hidden sections", () => {
  assert.equal(sectionViewerFor(null), null);
  assert.equal(sectionViewerFor({ canUsePortal: false, isAdmin: false }), null);
  assert.equal(sectionViewerFor({ canUsePortal: true, isAdmin: false }), "editor");
  assert.equal(sectionViewerFor({ canUsePortal: true, isAdmin: true }), "admin");
});

Deno.test("app.css hides every section before the first paint, and shows what stands in for it", async () => {
  // The formatter may wrap a selector anywhere it has a space.
  const css = (await Deno.readTextFile(new URL("../src/app.css", import.meta.url))).replaceAll(
    /\s+/gu,
    " ",
  );
  const rule = (selector: string) => css.includes(selector);
  for (const section of PUBLIC_SECTIONS) {
    assert.ok(
      rule(
        `html[data-sl-live]:not([data-sl-live~="${section}"], [data-sl-viewer]) [data-sl-needs~="${section}"]`,
      ),
      `hides ${section}`,
    );
    assert.ok(
      rule(
        `html:is(:not([data-sl-live]), [data-sl-live~="${section}"], [data-sl-viewer]) [data-sl-instead~="${section}"]`,
      ),
      `swaps ${section}`,
    );
    assert.ok(
      rule(`html[data-sl-live~="${section}"] [data-sl-preview-of="${section}"]`),
      `notes ${section}`,
    );
  }
  assert.ok(rule(`html:not([data-sl-live][data-sl-viewer]) [data-sl-preview-of]`));
  assert.ok(rule(`html:not([data-sl-viewer="admin"]) [data-sl-admin-only]`));
});

Deno.test("the home page keeps the events strip from before the portal until the ticker is live", async () => {
  const hero = await Deno.readTextFile(
    new URL("../src/lib/sections/home/Hero.svelte", import.meta.url),
  );
  assert.match(hero, /class="events-container" data-sl-instead="ticker"/u);
  assert.match(hero, /class="ticker-slot" data-sl-needs="ticker"/u);
  assert.match(hero, /Check out CollegeCart from the Labrador committee!/u);
  assert.match(hero, /https:\/\/collegecart\.org\//u);
  const header = await Deno.readTextFile(
    new URL("../src/lib/sections/home/Header.svelte", import.meta.url),
  );
  assert.match(header, /url: "\/projects\/", text: "Projects", section: "projects"/u);
  assert.match(header, /url: "\/committees\/", text: "Committees", section: "committees"/u);
  assert.match(header, /data-sl-needs=\{section\}/u);
  const projects = await Deno.readTextFile(
    new URL("../src/lib/sections/home/Projects.svelte", import.meta.url),
  );
  assert.match(projects, /href=\{projectPath\([^)]*\)\} data-sl-needs="projects"/u);
});
