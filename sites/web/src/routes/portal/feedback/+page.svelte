<script lang="ts">
  // My feedback (/portal/feedback/): what the person sent with the Feedback button, newest first,
  // with its kind, status and last activity; each opens its conversation. Admins switch between
  // Mine and All, filter by kind and status, and see how many are new. Open to everyone signed
  // in, with or without a role (access.ts). The service decides who sees what (routes/feedback.rs).
  import { onDestroy, untrack } from "svelte";
  import { goto } from "$app/navigation";
  import { page } from "$app/state";
  import MessageSquarePlus from "@lucide/svelte/icons/message-square-plus";
  import MessageSquareText from "@lucide/svelte/icons/message-square-text";
  import Paperclip from "@lucide/svelte/icons/paperclip";
  import Search from "@lucide/svelte/icons/search";
  import { get, isAbortError, isApiError } from "#lib/api/client.ts";
  import type { FeedbackListResponse, FeedbackSummary } from "#lib/api/types.ts";
  import { formatAbsolute, formatUpdated } from "#lib/portal/dates.ts";
  import {
    type FeedbackFilters,
    KIND_FILTERS,
    STATUS_FILTERS,
    STATUS_LABELS,
    STATUS_TONES,
    feedbackPath,
    filtersFrom,
    itemCount,
  } from "#lib/portal/feedback.ts";
  import KindLabel from "#lib/portal/feedback/KindLabel.svelte";
  import { getFeedbackDialog } from "#lib/portal/feedback/dialog.svelte.ts";
  import { getPortalSession } from "#lib/portal/session.svelte.ts";
  import {
    Avatar,
    Button,
    Callout,
    EmptyState,
    PageHeader,
    SegmentedControl,
    Select,
    Skeleton,
    StatusDot,
  } from "#lib/portal/ui/index.ts";

  const session = getPortalSession();
  const dialog = getFeedbackDialog();

  let response = $state.raw<FeedbackListResponse | null>(null);
  let items = $state.raw<FeedbackSummary[]>([]);
  let loadError = $state<string | null>(null);
  let loading = $state(false);
  let loadingMore = $state(false);
  let moreError = $state<string | null>(null);
  let announced = $state("");
  let controller: AbortController | null = null;

  const canTriage = $derived(response?.canTriage ?? session.permissions?.isAdmin ?? false);
  const filters = $derived(filtersFrom(page.url.searchParams, canTriage));
  const filtered = $derived(filters.kind !== null || filters.status !== null);
  const showFrom = $derived(filters.view === "all");
  const newCount = $derived(response?.newCount ?? null);

  const viewOptions = $derived([
    { value: "mine" as const, label: "Mine" },
    {
      value: "all" as const,
      label: newCount !== null && newCount > 0 ? `All, ${newCount.toString()} new` : "All",
    },
  ]);

  function query(current: FeedbackFilters, before: string | null = null) {
    return {
      view: current.view === "all" ? "all" : null,
      kind: current.kind,
      status: current.status,
      before,
    };
  }

  let firstLoad = true;

  async function load(current: FeedbackFilters): Promise<void> {
    controller?.abort();
    const mine = new AbortController();
    controller = mine;
    loading = true;
    loadError = null;
    moreError = null;
    try {
      const result = await get<FeedbackListResponse>("/feedback", {
        query: query(current),
        signal: mine.signal,
      });
      response = result;
      items = result.items;
      // The first list is the page itself, which the shell already announced.
      if (!firstLoad) announced = itemCount(result.items.length);
      firstLoad = false;
    } catch (error) {
      if (isAbortError(error)) return;
      loadError = isApiError(error)
        ? error.message
        : "We couldn\u2019t load your feedback. Try again.";
    } finally {
      if (controller === mine) loading = false;
    }
  }

  // Again whenever the filters change, and after something is sent from the dialog.
  $effect(() => {
    const current = filters;
    void dialog.sentCount;
    untrack(() => void load(current));
  });

  onDestroy(() => controller?.abort());

  async function showMore(): Promise<void> {
    const before = response?.nextBefore ?? null;
    if (before === null || loadingMore) return;
    loadingMore = true;
    moreError = null;
    try {
      const result = await get<FeedbackListResponse>("/feedback", {
        query: query(filters, before),
      });
      const known = new Set(items.map((item) => item.id));
      const added = result.items.filter((item) => !known.has(item.id));
      items = [...items, ...added];
      response = { ...result, items };
      announced = `Added ${itemCount(added.length)}. Showing ${items.length.toString()}.`;
    } catch (error) {
      moreError = isApiError(error) ? error.message : "We couldn\u2019t load more. Try again.";
    } finally {
      loadingMore = false;
    }
  }

  function setParams(changes: Record<string, string | null>): void {
    const params = new URLSearchParams(page.url.searchParams.toString());
    for (const [key, value] of Object.entries(changes)) {
      // "all" is each filter's default; for an admin "mine" is a choice and stays in the address.
      const isDefault = value === null || value === "" || value === "all" || (key === "view" && !canTriage);
      if (isDefault) params.delete(key);
      else params.set(key, value);
    }
    const search = params.toString();
    // Same page, new filters: keep focus and scroll where they are.
    void goto(search === "" ? page.url.pathname : `?${search}`, { replace: true, reset: false });
  }

  function clearFilters(): void {
    setParams({ kind: null, status: null });
  }

  /** "Sent just now", "Updated 2 hours ago", "Updated Nov 28". */
  function lastActivity(item: FeedbackSummary): string {
    const sent = item.lastActivityAt === item.createdAt;
    const when = formatUpdated(sent ? item.createdAt : item.lastActivityAt);
    return `${sent ? "Sent" : "Updated"} ${when === "Just now" ? "just now" : when}`;
  }

  function replies(count: number): string {
    if (count === 0) return "No replies";
    return count === 1 ? "1 reply" : `${count.toString()} replies`;
  }
</script>

<svelte:head>
  <title>{canTriage ? "Feedback" : "My feedback"} - ScottyLabs Portal</title>
</svelte:head>

<PageHeader
  title={canTriage ? "Feedback" : "My feedback"}
  description={canTriage
    ? "Bug reports, feature requests and comments from everyone in the portal. Reply, and set a status so people know what happens next."
    : "Bug reports, feature requests and comments you\u2019ve sent, with the replies from the team."}
>
  {#snippet actions()}
    <Button icon={MessageSquarePlus} size="lg" aria-haspopup="dialog" onclick={() => dialog.show()}>
      Send feedback
    </Button>
  {/snippet}
</PageHeader>

<div class="toolbar p-fields-compact">
  {#if canTriage}
    <SegmentedControl
      label="Whose feedback"
      options={viewOptions}
      value={filters.view}
      size="sm"
      onchange={(value) => setParams({ view: value })}
    />
  {/if}
  <Select
    aria-label="Kind"
    size="sm"
    options={KIND_FILTERS}
    value={filters.kind ?? "all"}
    onchange={(event) => setParams({ kind: event.currentTarget.value })}
  />
  <Select
    aria-label="Status"
    size="sm"
    options={STATUS_FILTERS}
    value={filters.status ?? "all"}
    onchange={(event) => setParams({ status: event.currentTarget.value })}
  />
</div>

<p class="p-sr-only" aria-live="polite">{announced}</p>

{#if loadError !== null}
  <Callout tone="error" title="We couldn&rsquo;t load the feedback" role="alert">
    {loadError}
    {#snippet actions()}
      <Button variant="outline" size="sm" onclick={() => void load(filters)}>Try again</Button>
    {/snippet}
  </Callout>
{:else if response === null}
  <div class="p-table-card" aria-busy="true">
    <p class="p-sr-only" role="status">Loading feedback</p>
    <table class="p-table" aria-hidden="true">
      <tbody>
        {#each [0, 1, 2] as row (row)}
          <tr>
            <td><div class="p-table__primary"><Skeleton width="32px" height="32px" radius="9px" /><Skeleton width="220px" height="14px" /></div></td>
            <td><Skeleton width="80px" height="14px" /></td>
            <td><Skeleton width="70px" height="14px" /></td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{:else if items.length === 0}
  <div class="p-table-card">
    {#if filtered}
      <EmptyState
        icon={Search}
        title="Nothing matches these filters"
        description="Try another kind or status, or clear the filters."
      >
        {#snippet actions()}
          <Button variant="outline" onclick={clearFilters}>Clear filters</Button>
        {/snippet}
      </EmptyState>
    {:else if filters.view === "all"}
      <EmptyState
        icon={MessageSquareText}
        title="No feedback yet"
        description="When someone sends a bug report, a feature request or a comment, it shows up here."
      />
    {:else}
      <EmptyState
        icon={MessageSquareText}
        title="Nothing sent yet"
        description="Found a bug, or have an idea for the portal? Send it with the Feedback button. It shows up here, with every reply."
      >
        {#snippet actions()}
          <Button icon={MessageSquarePlus} aria-haspopup="dialog" onclick={() => dialog.show()}>
            Send feedback
          </Button>
        {/snippet}
      </EmptyState>
    {/if}
  </div>
{:else}
  <div class={["p-table-card", loading && "list--loading"]} aria-busy={loading ? "true" : undefined}>
    <table class="p-table p-table--stack">
      <thead>
        <tr>
          <th scope="col">Feedback</th>
          {#if showFrom}<th scope="col">From</th>{/if}
          <th scope="col">Status</th>
          <th scope="col">Replies</th>
          <th scope="col">Last activity</th>
        </tr>
      </thead>
      <tbody>
        {#each items as item (item.id)}
          <tr class={[item.id === dialog.lastSentId && "p-table__row--highlight"]}>
            <td data-label="Feedback" class="p-table__cell--full">
              <div class="p-table__primary">
                <KindLabel kind={item.kind} show="icon" class="row-icon" />
                <div class="item">
                  <a class="item__title" href={feedbackPath(item.id)}>{item.title}</a>
                  <span class="item__meta">
                    <KindLabel kind={item.kind} show="text" />
                    {#if item.hasScreenshot}
                      <span class="item__shot">
                        <Paperclip size={12} strokeWidth={2} aria-hidden="true" />
                        Screenshot
                      </span>
                    {/if}
                  </span>
                </div>
              </div>
            </td>
            {#if showFrom}
              <td data-label="From">
                {#if item.author !== null}
                  <span class="from">
                    <Avatar initials={item.author.initials} size="sm" />
                    <span class="from__text">
                      <span>{item.mine ? "You" : item.author.name}</span>
                      <span class="from__id">{item.author.andrewId}</span>
                    </span>
                  </span>
                {:else}
                  <span class="p-table__muted">Someone who left</span>
                {/if}
              </td>
            {/if}
            <td data-label="Status">
              <StatusDot tone={STATUS_TONES[item.status]} label={STATUS_LABELS[item.status]} />
            </td>
            <td data-label="Replies" class="p-table__muted">{replies(item.replies)}</td>
            <td data-label="Last activity" class="p-table__muted">
              <time datetime={item.lastActivityAt} title={formatAbsolute(item.lastActivityAt)}>
                {lastActivity(item)}
              </time>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
  <div class="footer">
    <p class="p-table-footnote">
      Showing {items.length}{response.nextBefore === null ? "" : " so far"}, newest first.
      {#if filtered}<button type="button" class="reset" onclick={clearFilters}>Clear filters</button>{/if}
    </p>
    {#if response.nextBefore !== null}
      <Button variant="outline" size="sm" loading={loadingMore} onclick={() => void showMore()}>
        Show more
      </Button>
    {/if}
  </div>
  {#if moreError !== null}<Callout tone="error" role="alert" title={moreError} />{/if}
{/if}

<style>
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px 12px;
    margin: 28px 0 20px;
  }
  .list--loading {
    opacity: 0.6;
    transition: opacity var(--p-duration) var(--p-ease);
  }
  .item {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }
  .item__title {
    color: var(--p-text);
    font-size: 0.875rem;
    font-weight: 500;
    line-height: 20px;
    overflow-wrap: anywhere;
    text-decoration: none;
    border-radius: 3px;

    &:hover {
      text-decoration: underline;
      text-underline-offset: 3px;
    }
    &:focus-visible {
      outline: 2px solid var(--p-focus);
      outline-offset: 2px;
    }
  }
  .item__meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
  }
  .item__shot {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--p-text-tertiary);
    font-size: 0.75rem;
    line-height: 16px;
  }
  .from {
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }
  .from__text {
    display: flex;
    flex-direction: column;
    text-align: left;
  }
  .from__id {
    color: var(--p-text-tertiary);
    font-family: var(--p-mono);
    font-size: 0.75rem;
    line-height: 16px;
  }
  .footer {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: 12px;

    & .p-table-footnote {
      margin: 0;
    }
  }
  .reset {
    margin-left: 6px;
    color: var(--p-text);
    text-decoration: underline;
    text-underline-offset: 3px;
    cursor: pointer;

    &:focus-visible {
      outline: 2px solid var(--p-focus);
      outline-offset: 2px;
      border-radius: 2px;
    }
  }
  @media (max-width: 720px) {
    .p-table__primary > :global(.row-icon) {
      display: none;
    }
  }
</style>
