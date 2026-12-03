// Tests for the words on the portal's Public site screen (src/lib/portal/public-site.ts), where admins choose which sections of the public site are live. Run from sites/web with `deno test -A tests/`.
// The type-aware linter cannot see Deno's globals or node:assert's types, so calls on them read as untyped here.
/* oxlint-disable typescript/no-unsafe-call, typescript/no-unsafe-member-access */

import assert from "node:assert/strict";
import type { PublicSectionStatus } from "../src/lib/api/types.ts";
import {
  changeText,
  changedMessage,
  confirmCopy,
  liveSections,
  readinessText,
} from "../src/lib/portal/public-site.ts";

function status(
  overrides: Partial<PublicSectionStatus> & Pick<PublicSectionStatus, "section">,
): PublicSectionStatus {
  return {
    state: "hidden",
    isDefault: true,
    changedAt: null,
    changedBy: null,
    readiness: { count: 3, total: null },
    ...overrides,
  };
}

Deno.test("the Public site screen says how ready each section is", () => {
  assert.equal(
    readinessText(status({ section: "projects", readiness: { count: 15, total: null } })),
    "15 projects published",
  );
  assert.equal(
    readinessText(status({ section: "projects", readiness: { count: 1, total: null } })),
    "1 project published",
  );
  assert.equal(
    readinessText(status({ section: "projects", readiness: { count: 0, total: null } })),
    "No project is published yet",
  );
  assert.equal(
    readinessText(status({ section: "committees", readiness: { count: 5, total: 7 } })),
    "5 of 7 committee pages published",
  );
  assert.equal(
    readinessText(status({ section: "ticker", readiness: { count: 2, total: 6 } })),
    "2 announcements live, of 6 slots",
  );
  assert.equal(
    readinessText(status({ section: "ticker", readiness: { count: 0, total: 6 } })),
    "No announcement is live right now",
  );
});

Deno.test("the Public site screen says who changed a section, or that it follows the default", () => {
  assert.equal(
    changeText(status({ section: "projects" })),
    "Hidden until an admin makes it live. Nobody has changed it yet.",
  );
  assert.equal(
    changeText(status({ section: "projects", state: "live" })),
    "Live by default on this deployment. Nobody has changed it yet.",
  );
  const changed = changeText(
    status({
      section: "ticker",
      state: "live",
      isDefault: false,
      changedAt: "2026-11-28T15:30:00Z",
      changedBy: { id: "1", andrewId: "tkanz", name: "Thomas Kanz", initials: "TK" },
    }),
    new Date("2026-11-28T18:00:00Z"),
  );
  assert.equal(changed, "Made live by Thomas Kanz on Sat, Nov 28 at 10:30 AM.");
  assert.equal(
    changeText(status({ section: "ticker", isDefault: false, changedAt: null, changedBy: null })),
    "Hidden.",
  );
});

Deno.test("confirmations say what visitors will see", () => {
  const live = confirmCopy(status({ section: "projects" }));
  assert.equal(live.title, "Make Projects live?");
  assert.equal(live.action, "Make live");
  assert.match(live.description, /Projects page/u);
  assert.match(live.description, /within a minute/u);
  assert.equal(live.caution, null);
  const empty = confirmCopy(status({ section: "committees", readiness: { count: 0, total: 7 } }));
  assert.equal(empty.title, "Make the committee pages live?");
  assert.match(empty.caution ?? "", /No committee page is published yet/u);

  const hide = confirmCopy(status({ section: "ticker", state: "live" }));
  assert.equal(hide.title, "Hide the ticker?");
  assert.equal(hide.action, "Hide");
  assert.match(hide.description, /events strip/u);
  assert.match(hide.description, /People signed in to the portal still see everything/u);
  assert.equal(hide.caution, null);

  assert.equal(changedMessage("projects", "live"), "Visitors can now see Projects.");
  assert.equal(
    changedMessage("committees", "hidden"),
    "Visitors no longer see the committee pages.",
  );
  assert.deepEqual(
    liveSections([
      status({ section: "projects", state: "live" }),
      status({ section: "committees" }),
      status({ section: "ticker", state: "live" }),
    ]),
    ["projects", "ticker"],
  );
});
