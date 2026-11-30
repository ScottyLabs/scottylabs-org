<script lang="ts">
  // One piece of feedback: what was sent, with what was attached and the screenshot, then the
  // conversation (replies and changes of status, oldest first) and a reply box. Its sender may
  // withdraw it while it is new; admins see who sent it and when, and set its status. Open to its
  // sender and admins only; anyone else is told it cannot be found (routes/feedback.rs).
  import { onDestroy, onMount, tick, untrack } from "svelte";
  import { page } from "$app/state";
  import ArrowLeft from "@lucide/svelte/icons/arrow-left";
  import ChevronDown from "@lucide/svelte/icons/chevron-down";
  import CircleDot from "@lucide/svelte/icons/circle-dot";
  import ExternalLink from "@lucide/svelte/icons/external-link";
  import MessageSquareText from "@lucide/svelte/icons/message-square-text";
  import Send from "@lucide/svelte/icons/send";
  import Undo2 from "@lucide/svelte/icons/undo-2";
  import { get, isAbortError, isApiError, post, put } from "#lib/api/client.ts";
  import type {
    FeedbackEntry,
    FeedbackItem,
    FeedbackItemResponse,
    FeedbackStatusInput,
  } from "#lib/api/types.ts";
  import { characterCount } from "#lib/portal/content-export.ts";
  import { formatAbsolute, formatRelative } from "#lib/portal/dates.ts";
  import {
    ADMIN_STATUSES,
    type AdminStatus,
    FEEDBACK_PATH,
    KIND_COPY,
    MAX_TEXT_CHARS,
    STATUS_LABELS,
    STATUS_MEANINGS,
    STATUS_TONES,
    contextLines,
    replyProblem,
    statusChangeText,
  } from "#lib/portal/feedback.ts";
  import KindLabel from "#lib/portal/feedback/KindLabel.svelte";
  import { getToasts } from "#lib/portal/toasts.svelte.ts";
  import {
    Avatar,
    Badge,
    Button,
    Callout,
    Dialog,
    EmptyState,
    Field,
    Menu,
    PageHeader,
    Skeleton,
    StatusDot,
    TextArea,
  } from "#lib/portal/ui/index.ts";
  import type { MenuItem } from "#lib/portal/ui/index.ts";

  const toasts = getToasts();
  const id = $derived(page.params.id ?? "");

  let item = $state.raw<FeedbackItem | null>(null);
  let loadError = $state<{ notFound: boolean; message: string } | null>(null);
  let controller: AbortController | null = null;

  async function load(current: string, quietly = false): Promise<void> {
    controller?.abort();
    const mine = new AbortController();
    controller = mine;
    if (!quietly) loadError = null;
    try {
      const response = await get<FeedbackItemResponse>(`/feedback/${encodeURIComponent(current)}`, {
        signal: mine.signal,
      });
      item = response.item;
      loadError = null;
    } catch (error) {
      if (isAbortError(error) || quietly) return;
      item = null;
      loadError = {
        notFound: isApiError(error) && error.status === 404,
        message: isApiError(error) ? error.message : "We couldn\u2019t load it. Try again.",
      };
    }
  }

  $effect(() => {
    const current = id;
    untrack(() => {
      item = null;
      void load(current);
    });
  });

  // Coming back to the tab shows replies written meanwhile.
  function onVisible(): void {
    if (document.visibilityState === "visible" && item !== null) void load(item.id, true);
  }

  onMount(() => {
    document.addEventListener("visibilitychange", onVisible);
    return () => document.removeEventListener("visibilitychange", onVisible);
  });

  onDestroy(() => controller?.abort());

  const backHref = $derived(
    item !== null && !item.mine && item.canChangeStatus ? `${FEEDBACK_PATH}?view=all` : FEEDBACK_PATH,
  );
  const backLabel = $derived(
    item !== null && !item.mine && item.canChangeStatus ? "All feedback" : "My feedback",
  );
  const attached = $derived(item === null ? [] : contextLines(item.context));

  function who(person: FeedbackEntry["author"], mine: boolean): string {
    if (mine) return "You";
    return person?.name ?? "Someone who has left";
  }

  // ---------------------------------------------------------------------------
  // Replying

  let reply = $state("");
  let replyError = $state<string | null>(null);
  let replying = $state(false);
  let replyInput = $state<HTMLTextAreaElement | null>(null);

  async function sendReply(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (item === null || replying) return;
    const problem = replyProblem(reply);
    if (problem !== null) {
      replyError = problem;
      replyInput?.focus();
      return;
    }
    replying = true;
    replyError = null;
    try {
      const response = await post<FeedbackItemResponse>(
        `/feedback/${encodeURIComponent(item.id)}/replies`,
        { body: reply.trim() },
      );
      item = response.item;
      reply = "";
      toasts.success("Reply sent.");
    } catch (error) {
      if (isApiError(error) && error.status === 409) {
        toasts.error(error.message);
        void load(item.id, true);
      } else {
        replyError = isApiError(error)
          ? (error.field("body") ?? error.message)
          : "We couldn\u2019t send your reply. Try again.";
        await tick();
        replyInput?.focus();
      }
    } finally {
      replying = false;
    }
  }

  // ---------------------------------------------------------------------------
  // Status (admins)

  let savingStatus = $state(false);

  async function changeStatus(status: AdminStatus): Promise<void> {
    if (item === null || savingStatus || status === item.status) return;
    savingStatus = true;
    try {
      const response = await put<FeedbackItemResponse>(
        `/feedback/${encodeURIComponent(item.id)}/status`,
        { status } satisfies FeedbackStatusInput,
      );
      item = response.item;
      toasts.success(`Marked as ${STATUS_LABELS[status]}.`);
    } catch (error) {
      toasts.error(
        isApiError(error) ? error.message : "We couldn\u2019t change the status. Try again.",
      );
      void load(item.id, true);
    } finally {
      savingStatus = false;
    }
  }

  const statusItems = $derived.by((): MenuItem[] =>
    ADMIN_STATUSES.map((status) => ({
      label: status === item?.status ? `${STATUS_LABELS[status]} (now)` : `Mark as ${STATUS_LABELS[status]}`,
      icon: CircleDot,
      disabled: status === item?.status,
      onSelect: () => void changeStatus(status),
    })),
  );

  // ---------------------------------------------------------------------------
  // Withdrawing (the sender, while it is new)

  let confirming = $state(false);
  let withdrawing = $state(false);
  let withdrawError = $state<string | null>(null);

  async function withdraw(): Promise<void> {
    if (item === null || withdrawing) return;
    withdrawing = true;
    withdrawError = null;
    try {
      const response = await post<FeedbackItemResponse>(
        `/feedback/${encodeURIComponent(item.id)}/withdraw`,
      );
      withdrawing = false;
      confirming = false;
      item = response.item;
      toasts.success("Withdrawn. Thanks for letting us know.");
    } catch (error) {
      withdrawing = false;
      withdrawError = isApiError(error)
        ? error.message
        : "We couldn\u2019t withdraw it. Try again.";
    }
  }
</script>

<svelte:head>
  <title>{item?.title ?? "Feedback"} - ScottyLabs Portal</title>
</svelte:head>

<div class="back">
  <Button variant="subtle" size="sm" icon={ArrowLeft} href={backHref}>{backLabel}</Button>
</div>

{#if loadError !== null}
  {#if loadError.notFound}
    <PageHeader title="We couldn&rsquo;t find that feedback" />
    <div class="p-table-card missing">
      <EmptyState
        icon={MessageSquareText}
        title="It may have been deleted, or it isn&rsquo;t yours"
        description="Feedback is open only to the person who sent it and to admins."
      >
        {#snippet actions()}
          <Button variant="outline" href={FEEDBACK_PATH}>Go to My feedback</Button>
        {/snippet}
      </EmptyState>
    </div>
  {:else}
    <PageHeader title="Feedback" />
    <Callout tone="error" title="We couldn&rsquo;t load it" role="alert" class="missing">
      {loadError.message}
      {#snippet actions()}
        <Button variant="outline" size="sm" onclick={() => void load(id)}>Try again</Button>
      {/snippet}
    </Callout>
  {/if}
{:else if item === null}
  <div class="loading" aria-busy="true">
    <p class="p-sr-only" role="status">Loading feedback</p>
    <h1 class="p-sr-only" tabindex="-1">Feedback</h1>
    <Skeleton width="55%" height="28px" />
    <Skeleton width="100%" height="160px" radius="16px" />
    <Skeleton width="100%" height="96px" radius="16px" />
  </div>
{:else}
  <PageHeader title={item.title}>
    {#snippet eyebrow()}
      {#if item !== null}
        <span class="eyebrow">
          <KindLabel kind={item.kind} />
          <StatusDot tone={STATUS_TONES[item.status]} label={STATUS_LABELS[item.status]} size="sm" />
        </span>
      {/if}
    {/snippet}
  </PageHeader>

  <div class="thread">
    <div class="thread__main">
      <article class="card" aria-labelledby="feedback-original">
        <header class="entry__head">
          {#if item.author !== null}<Avatar initials={item.author.initials} />{/if}
          <div class="entry__who">
            <h2 id="feedback-original" class="entry__name">
              {who(item.author, item.mine)}
              <span class="p-sr-only">, {KIND_COPY[item.kind].label.toLowerCase()}</span>
            </h2>
            <time class="entry__time" datetime={item.createdAt} title={formatAbsolute(item.createdAt)}>
              Sent {formatRelative(item.createdAt)}
            </time>
          </div>
        </header>
        <p class="text">{item.description}</p>
        {#if item.screenshot !== null}
          <figure class="shot">
            <a class="shot__link" href={item.screenshot.url} target="_blank" rel="noopener noreferrer">
              <img
                src={item.screenshot.url}
                width={item.screenshot.width}
                height={item.screenshot.height}
                alt="Screenshot sent with this report"
                loading="lazy"
              />
            </a>
            <figcaption class="shot__caption">
              <a href={item.screenshot.url} target="_blank" rel="noopener noreferrer">
                Open the screenshot full size<span class="p-sr-only"> (opens in a new tab)</span>
              </a>
              <ExternalLink size={12} strokeWidth={2} aria-hidden="true" />
            </figcaption>
          </figure>
        {/if}
      </article>

      <section class="conversation" aria-labelledby="feedback-conversation">
        <h2 id="feedback-conversation" class="section-title">Conversation</h2>
        {#if item.entries.length === 0}
          <p class="muted">
            {item.mine
              ? "No replies yet. You\u2019ll see the team\u2019s replies and any change of status here."
              : "No replies yet."}
          </p>
        {:else}
          <ol class="timeline">
            {#each item.entries as entry (entry.id)}
              {#if entry.kind === "status" && entry.to !== null}
                <li class="timeline__status">
                  <span class={["timeline__dot", `timeline__dot--${STATUS_TONES[entry.to]}`]} aria-hidden="true"></span>
                  <span>
                    {statusChangeText(who(entry.author, false), entry.to, entry.mine)}
                    <time datetime={entry.createdAt} title={formatAbsolute(entry.createdAt)} class="timeline__time">
                      {formatRelative(entry.createdAt)}
                    </time>
                  </span>
                </li>
              {:else}
                <li class={["card", "reply", !entry.bySender && "reply--team"]}>
                  <div class="entry__head">
                    {#if entry.author !== null}<Avatar initials={entry.author.initials} size="sm" />{/if}
                    <div class="entry__who entry__who--inline">
                      <span class="entry__name">{who(entry.author, entry.mine)}</span>
                      {#if !entry.bySender}<Badge tone="info">Portal team</Badge>{/if}
                      <time class="entry__time" datetime={entry.createdAt} title={formatAbsolute(entry.createdAt)}>
                        {formatRelative(entry.createdAt)}
                      </time>
                    </div>
                  </div>
                  <p class="text">{entry.body}</p>
                </li>
              {/if}
            {/each}
          </ol>
        {/if}

        {#if item.canReply}
          <form class="reply-form" novalidate onsubmit={sendReply}>
            <Field
              label={item.mine ? "Add to it, or answer the team" : "Reply"}
              error={replyError}
              counter={{ length: characterCount(reply.trim()), max: MAX_TEXT_CHARS }}
            >
              <TextArea
                bind:value={reply}
                bind:ref={replyInput}
                rows={3}
                oninput={() => (replyError = null)}
              />
            </Field>
            <div class="reply-form__actions">
              <Button type="submit" icon={Send} loading={replying}>Send reply</Button>
            </div>
          </form>
        {:else if item.status === "withdrawn"}
          <p class="muted">It was withdrawn, so it can&rsquo;t take replies.</p>
        {/if}
      </section>
    </div>

    <aside class="thread__side" aria-label="About this feedback">
      <section class="card" aria-labelledby="feedback-details">
        <h2 id="feedback-details" class="section-title">Details</h2>
        <dl class="details">
          <div>
            <dt>Status</dt>
            <dd>
              <StatusDot tone={STATUS_TONES[item.status]} label={STATUS_LABELS[item.status]} />
              <span class="details__note">{item.mine || item.status !== "withdrawn" ? STATUS_MEANINGS[item.status] : "The person who sent it withdrew it."}</span>
            </dd>
          </div>
          <div>
            <dt>Kind</dt>
            <dd>{KIND_COPY[item.kind].label}</dd>
          </div>
          <div>
            <dt>Sent by</dt>
            <dd>
              {#if item.author === null}
                Someone who has left
              {:else}
                {item.mine ? `You (${item.author.name})` : item.author.name}
                <span class="details__id">{item.author.andrewId}</span>
              {/if}
            </dd>
          </div>
          <div>
            <dt>Sent</dt>
            <dd><time datetime={item.createdAt}>{formatAbsolute(item.createdAt)}</time></dd>
          </div>
          {#if item.lastActivityAt !== item.createdAt}
            <div>
              <dt>Last activity</dt>
              <dd><time datetime={item.lastActivityAt}>{formatAbsolute(item.lastActivityAt)}</time></dd>
            </div>
          {/if}
        </dl>
        {#if item.canChangeStatus}
          <Menu items={statusItems} label="Change the status" align="start" width={240}>
            {#snippet trigger(props)}
              <button {...props} type="button" class="status-button" disabled={savingStatus}>
                {savingStatus ? "Saving the status" : "Change status"}
                <ChevronDown size={14} strokeWidth={2} aria-hidden="true" />
              </button>
            {/snippet}
          </Menu>
        {/if}
        {#if item.canWithdraw}
          <Button variant="outline" size="sm" icon={Undo2} onclick={() => { withdrawError = null; confirming = true; }}>
            Withdraw
          </Button>
          <p class="details__note">You can withdraw it until someone on the team acts on it.</p>
        {/if}
      </section>

      <section class="card" aria-labelledby="feedback-attached">
        <h2 id="feedback-attached" class="section-title">Sent with it</h2>
        {#if attached.length === 0}
          <p class="muted">Nothing was attached.</p>
        {:else}
          <dl class="details">
            {#each attached as line (line.label)}
              <div>
                <dt>{line.label}</dt>
                <dd class={line.mono ? "details__mono" : undefined}>{line.value}</dd>
              </div>
            {/each}
          </dl>
        {/if}
      </section>
    </aside>
  </div>

  <Dialog
    bind:open={confirming}
    title={`Withdraw this ${KIND_COPY[item.kind].label.toLowerCase()}?`}
    description={"The team stops looking at it, and it can\u2019t take replies. It\u2019s deleted after 90 days. You can\u2019t undo this, but you can always send it again."}
    size="sm"
    dismissible={!withdrawing}
  >
    {#if withdrawError !== null}<Callout tone="error" role="alert" title={withdrawError} />{/if}
    {#snippet footer()}
      <Button variant="outline" disabled={withdrawing} onclick={() => (confirming = false)}>Keep it</Button>
      <Button variant="danger" loading={withdrawing} onclick={() => void withdraw()}>Withdraw</Button>
    {/snippet}
  </Dialog>
{/if}

<style>
  .back {
    margin: -8px 0 16px -8px;
  }
  :global(.missing) {
    margin-top: 24px;
  }
  .loading {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  .eyebrow {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 16px;
  }
  .thread {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 320px;
    align-items: start;
    gap: 24px;
    margin-top: 24px;
    color: var(--p-text);
    font-family: var(--p-font);
  }
  .thread__main,
  .thread__side {
    display: flex;
    flex-direction: column;
    gap: 16px;
    min-width: 0;
  }
  .card {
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
  .card > :global(.p-button) {
    align-self: flex-start;
  }
  .section-title {
    margin: 0;
    color: var(--p-text);
    font-size: 1rem;
    font-weight: 600;
    line-height: 24px;
  }
  .entry__head {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .entry__who {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .entry__who--inline {
    flex-direction: row;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 8px;
  }
  .entry__name {
    margin: 0;
    color: var(--p-text);
    font-size: 0.875rem;
    font-weight: 500;
    line-height: 20px;
  }
  .entry__time {
    color: var(--p-text-tertiary);
    font-size: 0.75rem;
    line-height: 16px;
  }
  /* Plain text as it was written, with its line breaks; never markup. */
  .text {
    margin: 0;
    color: var(--p-text);
    font-size: 0.9375rem;
    line-height: 24px;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .shot {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin: 0;
  }
  .shot__link {
    display: block;
    overflow: hidden;
    border: 1px solid var(--p-border);
    border-radius: var(--p-radius);
    background: var(--p-surface-muted);

    &:focus-visible {
      outline: 2px solid var(--p-focus);
      outline-offset: 2px;
    }
    & img {
      display: block;
      width: 100%;
      height: auto;
      max-height: 520px;
      object-fit: contain;
    }
  }
  .shot__caption {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--p-text-secondary);
    font-size: 0.8125rem;
    line-height: 18px;

    & a {
      color: var(--p-text);
      text-decoration: underline;
      text-underline-offset: 3px;
      border-radius: 2px;
    }
    & a:focus-visible {
      outline: 2px solid var(--p-focus);
      outline-offset: 2px;
    }
  }
  .conversation {
    display: flex;
    flex-direction: column;
    gap: 12px;
    margin-top: 8px;
  }
  .muted {
    margin: 0;
    color: var(--p-text-secondary);
    font-size: 0.875rem;
    line-height: 20px;
  }
  .timeline {
    display: flex;
    flex-direction: column;
    gap: 12px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .timeline__status {
    display: flex;
    align-items: baseline;
    gap: 10px;
    padding: 0 4px 0 20px;
    color: var(--p-text-secondary);
    font-size: 0.8125rem;
    line-height: 18px;
  }
  .timeline__time {
    margin-left: 6px;
    color: var(--p-text-tertiary);
    font-size: 0.75rem;
  }
  .timeline__dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--p-neutral);
    transform: translateY(-1px);
  }
  .timeline__dot--success {
    background: var(--p-success);
  }
  .timeline__dot--warning {
    background: var(--p-warning);
  }
  .timeline__dot--info {
    background: var(--p-info);
  }
  .reply {
    gap: 10px;
    padding: 16px 20px;
  }
  .reply--team {
    border-color: #b9d9f5;
    background: #f7fbff;
  }
  .reply-form {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin-top: 4px;
  }
  .reply-form__actions {
    display: flex;
    justify-content: flex-end;
  }
  .details {
    display: flex;
    flex-direction: column;
    gap: 12px;
    margin: 0;

    & div {
      display: flex;
      flex-direction: column;
      gap: 2px;
    }
    & dt {
      color: var(--p-text-tertiary);
      font-size: 0.75rem;
      line-height: 16px;
    }
    & dd {
      display: flex;
      flex-wrap: wrap;
      align-items: baseline;
      gap: 2px 8px;
      margin: 0;
      color: var(--p-text);
      font-size: 0.875rem;
      line-height: 20px;
      overflow-wrap: anywhere;
    }
  }
  .details__id,
  .details__mono {
    font-family: var(--p-mono);
    font-size: 0.75rem;
  }
  .details__id {
    color: var(--p-text-tertiary);
  }
  .details__note {
    margin: 0;
    flex-basis: 100%;
    color: var(--p-text-tertiary);
    font-size: 0.75rem;
    line-height: 16px;
  }
  .status-button {
    box-sizing: border-box;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    height: 34px;
    padding: 0 12px;
    border: 1px solid var(--p-border);
    border-radius: var(--p-radius);
    background: var(--p-surface);
    color: var(--p-text);
    font-family: var(--p-font);
    font-size: 0.8125rem;
    font-weight: 500;
    cursor: pointer;

    &:hover:not(:disabled) {
      background: var(--p-surface-muted);
    }
    &:focus-visible {
      outline: 2px solid var(--p-focus);
      outline-offset: 2px;
    }
    &:disabled {
      color: var(--p-text-secondary);
      cursor: progress;
    }
  }
  @media (max-width: 900px) {
    .thread {
      grid-template-columns: minmax(0, 1fr);
    }
  }
  @media (max-width: 480px) {
    .card {
      padding: 16px;
    }
    .reply {
      padding: 14px 16px;
    }
    .reply-form__actions > :global(.p-button) {
      width: 100%;
    }
  }
</style>
