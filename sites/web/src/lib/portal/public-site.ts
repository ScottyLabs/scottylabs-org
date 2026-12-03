// Words for the portal's Public site screen (/portal/site/), where admins choose which sections of the public site are live (services/site/src/launch.rs, src/lib/site/sections.ts). Kept free of
// Svelte so the copy can be tested.

import type { PublicSection, PublicSectionState, PublicSectionStatus } from "../api/types.ts";
import { formatDateTimeLong } from "./dates.ts";

interface SectionCopy {
  /** The card's heading. */
  title: string;
  /** In a sentence, after "Visitors can now see". */
  inSentence: string;
  /** What it covers. */
  covers: string;
  /** Where the View link goes. */
  path: string;
}

export const SECTION_COPY: Record<PublicSection, SectionCopy> = {
  projects: {
    title: "Projects",
    inSentence: "Projects",
    covers:
      "The Projects page, a page for every published project, and the Projects link in the site header.",
    path: "/projects/",
  },
  committees: {
    title: "Committee pages",
    inSentence: "the committee pages",
    covers:
      "The Committees page, a page for each committee, and the Committees link in the site header.",
    path: "/committees/",
  },
  ticker: {
    title: "Home page ticker",
    inSentence: "the ticker",
    covers:
      "The news ticker under the home page hero, with the announcements posted in the portal.",
    path: "/",
  },
};

function count(n: number, one: string, many: string): string {
  return `${n} ${n === 1 ? one : many}`;
}

/** "15 projects published", "7 of 7 committee pages published", "2 of 6 ticker slots in use". */
export function readinessText(status: Pick<PublicSectionStatus, "section" | "readiness">): string {
  const { count: n, total } = status.readiness;
  if (status.section === "projects") {
    return n === 0 ? "No project is published yet" : `${count(n, "project", "projects")} published`;
  }
  if (status.section === "committees") return `${n} of ${total ?? 7} committee pages published`;
  return n === 0
    ? "No announcement is live right now"
    : `${count(n, "announcement", "announcements")} live, of ${total ?? 6} slots`;
}

/** Who changed it last and when, or that it still follows the deployment's default. */
export function changeText(status: PublicSectionStatus, now: Date = new Date()): string {
  if (status.isDefault) {
    return status.state === "live"
      ? "Live by default on this deployment. Nobody has changed it yet."
      : "Hidden until an admin makes it live. Nobody has changed it yet.";
  }
  const verb = status.state === "live" ? "Made live" : "Hidden";
  const by = status.changedBy === null ? "" : ` by ${status.changedBy.name}`;
  const when = status.changedAt === null ? "" : ` on ${formatDateTimeLong(status.changedAt, now)}`;
  return `${verb}${by}${when}.`;
}

export interface ConfirmCopy {
  title: string;
  description: string;
  /** Something to know first, such as nothing to show yet. */
  caution: string | null;
  action: string;
}

/** The confirmation for changing `status` to the other state: what visitors will see. */
export function confirmCopy(status: PublicSectionStatus): ConfirmCopy {
  const copy = SECTION_COPY[status.section];
  const empty = status.readiness.count === 0;
  if (status.state === "hidden") {
    const description = {
      projects:
        "Visitors will see the Projects page, the page of every published project and the Projects link in the site header, and committee pages will list their projects.",
      committees:
        "Visitors will see the Committees page, every published committee page and the Committees link in the site header.",
      ticker:
        "Visitors will see the news ticker under the home page hero, with the live announcements, in place of the events strip.",
    }[status.section];
    const caution = empty
      ? {
          projects: "No project is published yet, so the Projects page will be empty.",
          committees: "No committee page is published yet, so the Committees page will be empty.",
          ticker:
            "No announcement is live right now, so the ticker shows nothing until one is posted.",
        }[status.section]
      : null;
    return {
      title: `Make ${copy.inSentence} live?`,
      description: `${description} They see it within a minute.`,
      caution,
      action: "Make live",
    };
  }
  const description = {
    projects:
      "Visitors will get a page not found at /projects/ and at every project page, the Projects link leaves the site header, and committee pages stop listing projects.",
    committees:
      "Visitors will get a page not found at /committees/ and at every committee page, and the Committees link leaves the site header.",
    ticker:
      "Visitors will see the events strip from before the portal in place of the ticker. Announcements keep running in the portal.",
  }[status.section];
  return {
    title: `Hide ${copy.inSentence}?`,
    description: `${description} People signed in to the portal still see everything.`,
    caution: null,
    action: "Hide",
  };
}

/** The toast after a change. */
export function changedMessage(section: PublicSection, state: PublicSectionState): string {
  const name = SECTION_COPY[section].inSentence;
  return state === "live" ? `Visitors can now see ${name}.` : `Visitors no longer see ${name}.`;
}

/** The sections that are live, from the service's answer. */
export function liveSections(statuses: readonly PublicSectionStatus[]): PublicSection[] {
  return statuses.filter((status) => status.state === "live").map((status) => status.section);
}
