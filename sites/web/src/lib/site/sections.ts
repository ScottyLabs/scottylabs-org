// The public site's launch switches (services/site/src/launch.rs), as a page knows them. The site service writes them on every page's <html> element as it serves it:
//
//   data-sl-live="projects ticker"   the sections visitors see
//   data-sl-viewer="admin"           someone signed in to the portal ("admin" or "editor") while a
//                                    section is hidden; they see every section
//
// Pages are prerendered once for everyone, so app.css hides what this visitor does not see before the first paint, with these attributes on the elements concerned:
//
//   data-sl-needs="projects"         shown only while the section shows to this visitor
//   data-sl-instead="ticker"         shown only while it does not (the events strip)
//   data-sl-preview-of="projects"    shown only to someone signed in to the portal while the section
//                                    is not live: the "not public yet" notes
//   data-sl-admin-only               inside a note: shown only to admins
//
// The app reads the same attributes for loading pages and data in the browser, so client-side navigation follows the switches too. A page without them (Vite in development) shows every section; the service still enforces the switches in its API.

import { PUBLIC_SECTIONS, type PublicSection } from "../api/types.ts";

export const LIVE_ATTRIBUTE = "data-sl-live";
export const VIEWER_ATTRIBUTE = "data-sl-viewer";

/** Where admins make sections live. */
export const PUBLIC_SITE_SETTINGS = "/portal/site/";

export type SectionViewer = "admin" | "editor";

export interface SectionState {
  /** The live sections, or null when the page does not say: then every section shows. */
  readonly live: ReadonlySet<PublicSection> | null;
  /** Someone signed in to the portal, who sees every section. */
  readonly viewer: SectionViewer | null;
}

/** What the state is read from and written to: the page's <html> element. */
export interface SectionRoot {
  getAttribute(name: string): string | null;
  setAttribute(name: string, value: string): void;
  removeAttribute(name: string): void;
}

export function isPublicSection(value: string): value is PublicSection {
  return (PUBLIC_SECTIONS as readonly string[]).includes(value);
}

export function readSectionState(root: Pick<SectionRoot, "getAttribute">): SectionState {
  const words = root.getAttribute(LIVE_ATTRIBUTE);
  const live =
    words === null ? null : new Set(words.split(/\s+/u).filter((word) => isPublicSection(word)));
  const viewer = root.getAttribute(VIEWER_ATTRIBUTE);
  return { live, viewer: viewer === "admin" || viewer === "editor" ? viewer : null };
}

/** Whether this visitor sees the section: it is live, the page does not say, or they are signed in to the portal. */
export function sectionShown(state: SectionState, section: PublicSection): boolean {
  return state.live === null || state.live.has(section) || state.viewer !== null;
}

/** Whether the section shows only because the visitor is signed in to the portal: their preview of it. */
export function sectionPreviewed(state: SectionState, section: PublicSection): boolean {
  return state.live !== null && !state.live.has(section) && state.viewer !== null;
}

/**
 * The section whose pages are at `pathname`: /projects and below, /committees and below. The home
 * page belongs to none; the ticker is a part of it.
 */
export function sectionOfPage(pathname: string): PublicSection | null {
  for (const section of ["projects", "committees"] as const) {
    const base = `/${section}`;
    if (pathname === base || pathname.startsWith(`${base}/`)) return section;
  }
  return null;
}

/** The section a page's "not public yet" note is about: its own, or the ticker on the home page. */
export function previewSectionOf(pathname: string): PublicSection | null {
  return pathname === "/" ? "ticker" : sectionOfPage(pathname);
}

/** The sections' names for data-sl-live, in the site's order. */
export function liveWords(live: Iterable<PublicSection>): string {
  const set = new Set(live);
  return PUBLIC_SECTIONS.filter((section) => set.has(section)).join(" ");
}

/** The page's own <html> element, or null outside a browser (prerendering, tests). */
function pageRoot(): SectionRoot | null {
  const page = (globalThis as { document?: { documentElement: SectionRoot } }).document;
  return page?.documentElement ?? null;
}

const UNKNOWN: SectionState = { live: null, viewer: null };

/** The switches as this page was served with them. While prerendering, every section shows. */
export function currentSections(
  root: Pick<SectionRoot, "getAttribute"> | null = pageRoot(),
): SectionState {
  return root === null ? UNKNOWN : readSectionState(root);
}

/** Whether this visitor sees the section on this page. */
export function showsSection(section: PublicSection, root = pageRoot()): boolean {
  return sectionShown(currentSections(root), section);
}

/**
 * After an admin changes the switches in this tab: pages it opens from here on follow at once, as
 * the service will serve them. Pages served earlier in other tabs follow at their next load.
 */
export function writeLiveSections(live: Iterable<PublicSection>, root = pageRoot()): void {
  root?.setAttribute(LIVE_ATTRIBUTE, liveWords(live));
}

/**
 * When the portal learns who is signed in, or that nobody is any more: someone with a role sees
 * every section in this tab, as the service would show them after a reload, and nobody else does.
 */
export function writeSectionViewer(viewer: SectionViewer | null, root = pageRoot()): void {
  if (root === null) return;
  if (viewer === null) root.removeAttribute(VIEWER_ATTRIBUTE);
  else root.setAttribute(VIEWER_ATTRIBUTE, viewer);
}

/** The viewer attribute for someone with these permissions, or null without a role. */
export function sectionViewerFor(
  permissions: { readonly canUsePortal: boolean; readonly isAdmin: boolean } | null,
): SectionViewer | null {
  if (permissions === null || !permissions.canUsePortal) return null;
  return permissions.isAdmin ? "admin" : "editor";
}
