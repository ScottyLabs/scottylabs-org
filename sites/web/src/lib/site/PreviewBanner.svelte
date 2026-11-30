<script lang="ts">
  // Tells people signed in to the portal that what they are looking at is not public yet: a
  // section's pages, or the ticker on the home page (src/lib/site/sections.ts). Visitors never get
  // those pages, and the home page shows them the events strip instead. The note is in every copy
  // of the page, and app.css shows it only to the people it is for, from the state the service
  // writes on <html>, so it never flashes. Admins also get a link to where they make it live.
  //   <PreviewBanner section="projects" />
  import EyeOff from "@lucide/svelte/icons/eye-off";
  import type { PublicSection } from "../api/types.ts";
  import { PUBLIC_SITE_SETTINGS } from "./sections.ts";

  let { section }: { section: PublicSection } = $props();
</script>

<div class="sl-preview" data-sl-preview-of={section} role="note">
  <div class="sl-preview__inner">
    <EyeOff class="sl-preview__icon" size={18} strokeWidth={2} aria-hidden="true" />
    <p class="sl-preview__text">
      {#if section === "ticker"}
        The news ticker isn&rsquo;t public yet. Only people signed in to the portal can see it; visitors
        see the events strip instead.
      {:else}
        This page isn&rsquo;t public yet. Only people signed in to the portal can see it.
      {/if}
    </p>
    <a class="sl-preview__link" href={PUBLIC_SITE_SETTINGS} data-sl-admin-only>Make it live in the portal</a>
  </div>
</div>

<style>
  .sl-preview {
    border-bottom: 1px solid var(--p-border);
    background: var(--p-info-surface);
    color: var(--p-text);
    font-family: var(--p-font);
  }
  .sl-preview__inner {
    box-sizing: border-box;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 12px;
    max-width: 1400px;
    margin-inline: auto;
    padding: 12px 40px;
    @media (max-width: 768px) {
      padding: 12px 20px;
    }
  }
  .sl-preview :global(.sl-preview__icon) {
    flex: none;
    color: var(--p-info-text);
  }
  .sl-preview__text {
    flex: 1 1 280px;
    min-width: 0;
    margin: 0;
    color: var(--p-text);
    font-size: 0.9375rem;
    font-weight: 500;
    line-height: 22px;
  }
  .sl-preview__link {
    display: inline-flex;
    align-items: center;
    min-height: 32px;
    color: var(--p-info-text);
    font-size: 0.9375rem;
    font-weight: 600;
    line-height: 22px;
    text-decoration: underline;
    text-underline-offset: 3px;

    &:hover {
      color: var(--p-text);
    }
    &:focus-visible {
      border-radius: 4px;
      outline: 2px solid var(--p-focus);
      outline-offset: 2px;
    }
  }
</style>
