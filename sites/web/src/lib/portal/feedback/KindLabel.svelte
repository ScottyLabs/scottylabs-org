<script lang="ts">
  // A feedback item's kind: its icon, its name ("Bug report"), or both.
  import Bug from "@lucide/svelte/icons/bug";
  import Lightbulb from "@lucide/svelte/icons/lightbulb";
  import MessageSquare from "@lucide/svelte/icons/message-square";
  import type { FeedbackKind } from "../../api/types.ts";
  import { KIND_COPY } from "../feedback.ts";

  let {
    kind,
    show = "both",
    class: className,
  }: {
    kind: FeedbackKind;
    /** "icon" keeps the name for screen readers only. */
    show?: "icon" | "text" | "both";
    class?: string;
  } = $props();

  const ICONS = { bug: Bug, feature: Lightbulb, comment: MessageSquare } as const;
  const Icon = $derived(ICONS[kind]);
</script>

<span class={["kind", `kind--${show}`, className]}>
  {#if show !== "text"}
    <span class="kind__icon"><Icon size={show === "icon" ? 16 : 14} strokeWidth={2} aria-hidden="true" /></span>
  {/if}
  <span class={show === "icon" ? "p-sr-only" : "kind__name"}>{KIND_COPY[kind].label}</span>
</span>

<style>
  .kind {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--p-text-secondary);
    font-family: var(--p-font);
    font-size: 0.75rem;
    line-height: 16px;
    white-space: nowrap;
  }
  .kind__icon {
    display: grid;
    flex: none;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: 7px;
    background: var(--p-surface-muted);
    color: var(--p-text);
  }
  .kind--icon .kind__icon {
    width: 32px;
    height: 32px;
    border-radius: 9px;
  }
</style>
