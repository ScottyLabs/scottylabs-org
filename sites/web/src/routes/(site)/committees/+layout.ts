// While Committees is not live, visitors get the normal 404 page here (src/lib/site/sections.ts). The site service answers these addresses with status 404 and the bare shell, whose state makes this load render the error page; it also stops client-side navigation from any page. People signed in to the portal see the pages, with a note that they are not public yet. Prerendering shows them.
import { error } from "@sveltejs/kit";
import { browser } from "$app/env";
import { showsSection } from "#lib/site/sections.ts";
import type { LayoutLoad } from "./$types";

export const load: LayoutLoad = () => {
  if (browser && !showsSection("committees")) error(404, "Not found");
  return {};
};
