<script lang="ts">
  import type { Snippet } from "svelte";
  import { page } from "$app/state";
  import SiteFrame from "#lib/sections/home/SiteFrame.svelte";
  import PreviewBanner from "#lib/site/PreviewBanner.svelte";
  import { previewSectionOf } from "#lib/site/sections.ts";

  let { children }: { children: Snippet } = $props();

  // Pages of a section that is not live yet, and the home page's ticker, carry a note that only
  // people signed in to the portal see (src/lib/site/sections.ts).
  const previewSection = $derived(previewSectionOf(page.url.pathname));
</script>

<SiteFrame>
  {#if previewSection !== null}<PreviewBanner section={previewSection} />{/if}
  {@render children()}
</SiteFrame>
