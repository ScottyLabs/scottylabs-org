<script lang="ts">
  // Public site (admins): when visitors see each new section of scottylabs.org, the Projects
  // pages, the committee pages and the home page ticker (services/site/src/launch.rs). Until a
  // section is live, visitors see the site as it was, and everyone signed in to the portal sees it
  // with a note that it is not public yet. The service decides every rule; this page asks it.
  import { onMount, tick } from "svelte";
  import ExternalLink from "@lucide/svelte/icons/external-link";
  import Globe from "@lucide/svelte/icons/globe";
  import LayoutGrid from "@lucide/svelte/icons/layout-grid";
  import Megaphone from "@lucide/svelte/icons/megaphone";
  import SquareKanban from "@lucide/svelte/icons/square-kanban";
  import { get, isApiError, put } from "#lib/api/client.ts";
  import type {
    PublicSection,
    PublicSectionInput,
    PublicSectionStatus,
    PublicSectionsResponse,
  } from "#lib/api/types.ts";
  import {
    SECTION_COPY,
    changeText,
    changedMessage,
    confirmCopy,
    liveSections,
    readinessText,
  } from "#lib/portal/public-site.ts";
  import { CONTENT_EXPORT_PATH } from "#lib/portal/content-export.ts";
  import { getPortalSession } from "#lib/portal/session.svelte.ts";
  import { getToasts } from "#lib/portal/toasts.svelte.ts";
  import {
    Button,
    Callout,
    Dialog,
    EmptyState,
    PageHeader,
    Skeleton,
    StatusDot,
  } from "#lib/portal/ui/index.ts";
  import type { IconComponent } from "#lib/portal/ui/types.ts";
  import { writeLiveSections } from "#lib/site/sections.ts";

  const ICONS: Record<PublicSection, IconComponent> = {
    projects: SquareKanban,
    committees: LayoutGrid,
    ticker: Megaphone,
  };

  const session = getPortalSession();
  const toasts = getToasts();
  const allowed = $derived(session.permissions?.isAdmin ?? false);

  let sections = $state.raw<PublicSectionStatus[] | null>(null);
  let loadError = $state<string | null>(null);
  let now = $state(new Date());

  async function load(): Promise<void> {
    loadError = null;
    try {
      const response = await get<PublicSectionsResponse>("/site/sections");
      sections = response.sections;
      now = new Date();
    } catch (error) {
      loadError = isApiError(error) ? error.message : "We could not load the public site settings. Try again.";
    }
  }

  onMount(() => {
    if (allowed) void load();
  });

  // ---------------------------------------------------------------------------
  // Making a section live, or hiding it

  let confirming = $state.raw<PublicSectionStatus | null>(null);
  let dialogOpen = $state(false);
  let working = $state(false);
  let failure = $state<string | null>(null);
  const confirm = $derived(confirming === null ? null : confirmCopy(confirming));

  function ask(status: PublicSectionStatus): void {
    confirming = status;
    failure = null;
    dialogOpen = true;
  }

  async function change(): Promise<void> {
    if (confirming === null || working) return;
    const { section } = confirming;
    const state = confirming.state === "live" ? "hidden" : "live";
    failure = null;
    working = true;
    try {
      const response = await put<PublicSectionsResponse>(`/site/sections/${section}`, {
        state,
      } satisfies PublicSectionInput);
      sections = response.sections;
      now = new Date();
      // Public pages this tab opens from now on follow the change at once.
      writeLiveSections(liveSections(response.sections));
      working = false;
      dialogOpen = false;
      toasts.success(changedMessage(section, state), {
        label: "View on the site",
        href: SECTION_COPY[section].path,
        external: true,
      });
      // The button that opened the dialog now says the opposite; keep focus on it.
      await tick();
      document.querySelector<HTMLElement>(`#public-section-${section}-action`)?.focus();
    } catch (error) {
      working = false;
      failure = isApiError(error) ? error.message : "That did not work. Try again in a moment.";
    }
  }
</script>

<svelte:head>
  <title>Public site - ScottyLabs Portal</title>
</svelte:head>

{#if !allowed}
  <PageHeader title="Public site" />
  <EmptyState
    icon={Globe}
    title="Only admins choose what the public site shows."
    description={"Pages that aren\u2019t public yet show you a note when you open them on the site."}
  />
{:else}
  <PageHeader
    title="Public site"
    description={"Choose when visitors see each new part of scottylabs.org. Until then they see the site as it was, and everyone signed in to the portal sees everything, with a note on what isn\u2019t public yet."}
  />

  <div class="site-sections" aria-busy={sections === null && loadError === null}>
    {#if loadError !== null}
      <Callout tone="error" role="alert" title={loadError}>
        {#snippet actions()}
          <Button variant="outline" size="sm" onclick={() => void load()}>Try again</Button>
        {/snippet}
      </Callout>
    {:else if sections === null}
      {#each [0, 1, 2] as index (index)}
        <div class="site-section site-section--loading">
          <Skeleton width="40%" height="22px" />
          <Skeleton width="90%" height="16px" />
          <Skeleton width="60%" height="16px" />
        </div>
      {/each}
    {:else}
      <ul class="site-sections__list">
        {#each sections as status (status.section)}
          {@const copy = SECTION_COPY[status.section]}
          {@const Icon = ICONS[status.section]}
          {@const live = status.state === "live"}
          <li class="site-section">
            <div class="site-section__head">
              <span class="site-section__icon"><Icon size={18} strokeWidth={1.75} aria-hidden="true" /></span>
              <h2 class="site-section__title">{copy.title}</h2>
              <StatusDot tone={live ? "success" : "neutral"} label={live ? "Live" : "Hidden"} />
            </div>
            <p class="site-section__covers">{copy.covers}</p>
            <dl class="site-section__facts">
              <div>
                <dt>Ready</dt>
                <dd>{readinessText(status)}</dd>
              </div>
              <div>
                <dt>Changed</dt>
                <dd>{changeText(status, now)}</dd>
              </div>
            </dl>
            <div class="site-section__actions">
              <Button
                variant="subtle"
                size="sm"
                icon={ExternalLink}
                href={copy.path}
                target="_blank"
              >
                View on the site<span class="p-sr-only"> (opens in a new tab)</span>
              </Button>
              <Button
                id={`public-section-${status.section}-action`}
                variant={live ? "outline" : "filled"}
                size="sm"
                onclick={() => ask(status)}
              >
                {live ? "Hide" : "Make live"}<span class="p-sr-only">: {copy.title}</span>
              </Button>
            </div>
          </li>
        {/each}
      </ul>
      <p class="site-sections__footnote">
        A change reaches visitors within a minute. A section nobody has changed follows this
        deployment&rsquo;s default.
      </p>
      <p class="site-sections__footnote">
        Need a copy of the site&rsquo;s content? <a href={CONTENT_EXPORT_PATH}>Download a content export</a>.
      </p>
    {/if}
  </div>

  <Dialog
    bind:open={dialogOpen}
    title={confirm?.title ?? ""}
    description={confirm?.description}
    size="sm"
    dismissible={!working}
  >
    {#if confirm?.caution}<Callout tone="warning" title={confirm.caution} />{/if}
    {#if failure !== null}<Callout tone="error" role="alert" title={failure} />{/if}
    {#snippet footer()}
      <Button variant="outline" disabled={working} onclick={() => (dialogOpen = false)}>Cancel</Button>
      <Button
        variant={confirming?.state === "live" ? "danger" : "filled"}
        loading={working}
        onclick={() => void change()}
      >
        {confirm?.action ?? ""}
      </Button>
    {/snippet}
  </Dialog>
{/if}

<style>
  .site-sections {
    display: flex;
    flex-direction: column;
    gap: 16px;
    margin-top: 28px;
    color: var(--p-text);
    font-family: var(--p-font);
  }
  .site-sections__list {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 16px;
    margin: 0;
    padding: 0;
    list-style: none;

    @media (max-width: 1023px) {
      grid-template-columns: minmax(0, 1fr);
    }
  }
  .site-section {
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-width: 0;
    padding: 20px;
    border: 1px solid var(--p-border);
    border-radius: var(--p-radius-xl);
    background: var(--p-surface);
    color: var(--p-text);
  }
  .site-section--loading {
    gap: 12px;
  }
  .site-section__head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 10px;
  }
  .site-section__icon {
    display: grid;
    flex: none;
    width: 32px;
    height: 32px;
    place-items: center;
    border-radius: var(--p-radius-sm);
    background: var(--p-bg);
    color: var(--p-text-secondary);
  }
  .site-section__title {
    flex: 1 1 auto;
    margin: 0;
    color: var(--p-text);
    font-size: 1.125rem;
    font-weight: 600;
    line-height: 26px;
  }
  .site-section__covers {
    margin: 0;
    color: var(--p-text-secondary);
    font-size: 0.875rem;
    line-height: 20px;
  }
  .site-section__facts {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;

    & div {
      display: flex;
      flex-direction: column;
      gap: 2px;
    }
    & dt {
      color: var(--p-text-tertiary);
      font-family: var(--p-mono);
      font-size: 0.75rem;
      line-height: 16px;
    }
    & dd {
      margin: 0;
      color: var(--p-text);
      font-size: 0.875rem;
      line-height: 20px;
    }
  }
  .site-section__actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    margin-top: auto;
    padding-top: 4px;
  }
  .site-sections__footnote {
    margin: 0;
    color: var(--p-text-tertiary);
    font-size: 0.8125rem;
    line-height: 18px;

    & a {
      color: var(--p-text);
      text-decoration: underline;
      text-underline-offset: 2px;
    }
    & a:focus-visible {
      outline: 2px solid var(--p-focus);
      outline-offset: 2px;
      border-radius: 2px;
    }
  }
</style>
