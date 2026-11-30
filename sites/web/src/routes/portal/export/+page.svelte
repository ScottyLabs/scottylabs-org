<script lang="ts">
  // Content export (admins): an encrypted copy of the site's content (services/site/src/export).
  // The admin sees what an export holds and how large it is, picks the options and a password,
  // confirms, and the service builds the archive in the background. When it is ready the browser
  // downloads it once, straight to disk. The service decides every rule; this page asks it.
  import { onMount, tick } from "svelte";
  import Copy from "@lucide/svelte/icons/copy";
  import Download from "@lucide/svelte/icons/download";
  import Eye from "@lucide/svelte/icons/eye";
  import EyeOff from "@lucide/svelte/icons/eye-off";
  import FileLock from "@lucide/svelte/icons/file-lock";
  import KeyRound from "@lucide/svelte/icons/key-round";
  import { get, isAbortError, isApiError, post } from "#lib/api/client.ts";
  import type {
    ExportEstimateResponse,
    ExportOptions,
    ExportStartInput,
    ExportStatus,
  } from "#lib/api/types.ts";
  import {
    auditDescription,
    confirmLines,
    estimatedSize,
    formatSize,
    includedLines,
    mediaDescription,
    passwordProblems,
    progressPercent,
    progressText,
    suggestPassword,
  } from "#lib/portal/content-export.ts";
  import { formatTime } from "#lib/portal/dates.ts";
  import { getPortalSession } from "#lib/portal/session.svelte.ts";
  import { getToasts } from "#lib/portal/toasts.svelte.ts";
  import {
    Button,
    Callout,
    Checkbox,
    Dialog,
    EmptyState,
    Field,
    IconButton,
    PageHeader,
    Skeleton,
    TextInput,
  } from "#lib/portal/ui/index.ts";

  const session = getPortalSession();
  const toasts = getToasts();
  const allowed = $derived(session.permissions?.isAdmin ?? false);

  /** How often a building export is asked about. */
  const POLL_MS = 750;
  /** After the download starts, how long to wait before checking that the browser fetched it. */
  const CHECK_DOWNLOAD_MS = 2500;

  let estimate = $state.raw<ExportEstimateResponse | null>(null);
  let loadError = $state<string | null>(null);
  let options = $state<ExportOptions>({ includeMedia: true, includeAudit: false });
  const size = $derived(estimate === null ? null : estimatedSize(estimate, options));

  /** The export being prepared or waiting to be downloaded, if any. */
  let current = $state.raw<ExportStatus | null>(null);
  /** What the last export ended with, shown above the form. */
  let outcome = $state<{ tone: "success" | "error"; text: string } | null>(null);
  let announcement = $state("");

  const controller = new AbortController();

  async function load(): Promise<void> {
    loadError = null;
    try {
      const response = await get<ExportEstimateResponse>("/export/estimate", {
        signal: controller.signal,
      });
      estimate = response;
      // An export started earlier: one still building downloads here when it is ready; a ready one waits for the admin to ask.
      if (response.current !== null && current === null) void follow(response.current);
    } catch (error) {
      if (isAbortError(error)) return;
      loadError = isApiError(error)
        ? error.message
        : "We could not measure the export. Try again in a moment.";
    }
  }

  onMount(() => {
    if (allowed) void load();
    return () => controller.abort();
  });

  // ---------------------------------------------------------------------------
  // The password

  let password = $state("");
  let confirmation = $state("");
  let showPassword = $state(false);
  let showConfirmation = $state(false);
  let suggestion = $state<string | null>(null);
  let attempted = $state(false);
  let serverPasswordError = $state<string | null>(null);
  let passwordInput = $state<HTMLInputElement | null>(null);
  let confirmationInput = $state<HTMLInputElement | null>(null);
  const problems = $derived(passwordProblems(password, confirmation));
  const passwordError = $derived(serverPasswordError ?? (attempted ? problems.password : null));
  const confirmationError = $derived(attempted ? problems.confirm : null);

  function suggest(): void {
    const suggested = suggestPassword();
    suggestion = suggested;
    password = suggested;
    confirmation = suggested;
    showPassword = true;
    showConfirmation = true;
    serverPasswordError = null;
  }

  async function copySuggestion(): Promise<void> {
    if (suggestion === null) return;
    try {
      await navigator.clipboard.writeText(suggestion);
      toasts.success("Password copied. Keep it with the file.");
    } catch {
      toasts.error("We couldn\u2019t copy it. Select the password and copy it yourself.");
    }
  }

  function forgetPassword(): void {
    password = "";
    confirmation = "";
    suggestion = null;
    showPassword = false;
    showConfirmation = false;
    attempted = false;
  }

  // ---------------------------------------------------------------------------
  // Confirming and starting

  let dialogOpen = $state(false);
  let starting = $state(false);
  let startError = $state<string | null>(null);

  async function review(): Promise<void> {
    attempted = true;
    serverPasswordError = null;
    if (problems.password !== null) {
      await tick();
      passwordInput?.focus();
      return;
    }
    if (problems.confirm !== null) {
      await tick();
      confirmationInput?.focus();
      return;
    }
    startError = null;
    dialogOpen = true;
  }

  async function start(): Promise<void> {
    if (starting) return;
    starting = true;
    startError = null;
    try {
      const status = await post<ExportStatus>("/export", {
        password,
        ...options,
      } satisfies ExportStartInput);
      starting = false;
      dialogOpen = false;
      outcome = null;
      // The service has what it needs; the page keeps no copy.
      forgetPassword();
      void follow(status);
    } catch (error) {
      starting = false;
      if (isApiError(error) && error.field("password") !== undefined) {
        dialogOpen = false;
        serverPasswordError = error.field("password") ?? null;
        await tick();
        passwordInput?.focus();
        return;
      }
      startError = isApiError(error)
        ? error.message
        : "The export didn\u2019t start. Try again in a moment.";
    }
  }

  // ---------------------------------------------------------------------------
  // Following the export until it downloads

  const estimatedForCurrent = $derived(
    current === null || estimate === null ? 0 : estimatedSize(estimate, current.options),
  );
  const percent = $derived(
    current === null ? null : progressPercent(current, estimatedForCurrent),
  );

  function wait(ms: number): Promise<void> {
    return new Promise((resolve) => {
      setTimeout(resolve, ms);
    });
  }

  async function follow(status: ExportStatus): Promise<void> {
    current = status;
    if (status.state === "ready") {
      announcement = "Your export is ready to download.";
      return;
    }
    if (status.state === "building") announcement = "Preparing your export.";
    let latest = status;
    // One question at a time, each after the last answer.
    while (latest.state === "building") {
      // oxlint-disable-next-line no-await-in-loop
      await wait(POLL_MS);
      if (controller.signal.aborted) return;
      try {
        // oxlint-disable-next-line no-await-in-loop
        latest = await get<ExportStatus>(`/export/${latest.id}`, { signal: controller.signal });
      } catch (error) {
        if (isAbortError(error)) return;
        // A dropped request is asked again; the export keeps building meanwhile.
        continue;
      }
      current = latest;
    }
    if (latest.state === "ready") {
      announcement = "Your export is ready. The download is starting.";
      await download(latest);
    } else {
      finish(latest);
    }
  }

  /**
   * Lets the browser fetch the archive itself: a link with `download` saves the response to disk as
   * it arrives, so nothing is held in this page, and the portal stays open.
   */
  function saveFrom(url: string): void {
    const link = document.createElement("a");
    link.href = url;
    link.download = "";
    link.hidden = true;
    document.body.append(link);
    link.click();
    link.remove();
  }

  async function download(status: ExportStatus): Promise<void> {
    if (status.downloadUrl === null) return;
    saveFrom(status.downloadUrl);
    await wait(CHECK_DOWNLOAD_MS);
    if (controller.signal.aborted) return;
    try {
      const latest = await get<ExportStatus>(`/export/${status.id}`, {
        signal: controller.signal,
      });
      if (latest.state === "ready") {
        // The browser did not fetch it, for example because downloads are blocked for this site.
        current = latest;
        announcement = "Your export is ready to download.";
        return;
      }
      finish(latest);
    } catch (error) {
      if (isAbortError(error)) return;
      current = null;
    }
  }

  function finish(status: ExportStatus): void {
    current = null;
    // The export itself added to the audit log; measure again for the next one.
    void load();
    if (status.state === "downloaded") {
      outcome = {
        tone: "success",
        text: "Your export is downloading. Keep the password with the file.",
      };
      announcement = "";
      toasts.success("Your export is downloading. Keep the password with the file.");
    } else if (status.state === "failed") {
      outcome = {
        tone: "error",
        text: status.failure ?? "The export failed. Try again in a few minutes.",
      };
      announcement = outcome.text;
    } else if (status.state === "expired") {
      outcome = {
        tone: "error",
        text: "That export was deleted because it wasn\u2019t downloaded within 15 minutes. Start a new one.",
      };
      announcement = outcome.text;
    }
  }

  function startOver(): void {
    current = null;
    outcome = null;
  }

  const title = $derived(
    size === null
      ? "Download an encrypted export?"
      : `Download an encrypted export of about ${formatSize(size)}?`,
  );
</script>

<svelte:head>
  <title>Content export - ScottyLabs Portal</title>
</svelte:head>

{#if !allowed}
  <PageHeader title="Content export" />
  <EmptyState
    icon={FileLock}
    title="Only admins can download a content export."
    description={"Ask an admin if you need a copy of the site\u2019s content."}
  />
{:else}
  <PageHeader
    title="Content export"
    description={"Download an encrypted copy of everything the portal manages, to keep or to move elsewhere. It opens only with the password you choose here."}
  />

  <p class="p-sr-only" role="status">{announcement}</p>

  <div class="export">
    {#if outcome !== null}
      <Callout tone={outcome.tone} role={outcome.tone === "error" ? "alert" : "status"} title={outcome.text} />
    {/if}

    {#if current !== null && current.state === "building"}
      <section class="export__card export__progress" aria-labelledby="export-progress-title">
        <h2 id="export-progress-title" class="export__title">Preparing your export</h2>
        <div
          class={["export__bar", percent === null && "export__bar--waiting"]}
          role="progressbar"
          aria-labelledby="export-progress-title"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={percent ?? undefined}
          aria-valuetext={progressText(current, estimatedForCurrent)}
        >
          <span class="export__bar-fill" style:width={percent === null ? undefined : `${percent}%`}></span>
        </div>
        <p class="export__muted">{progressText(current, estimatedForCurrent)}</p>
        <p class="export__muted">
          The download starts here when it&rsquo;s ready. If you leave, come back to this page
          within 15 minutes of it finishing to download it.
        </p>
      </section>
    {:else if current !== null && current.state === "ready"}
      <section class="export__card" aria-labelledby="export-ready-title">
        <h2 id="export-ready-title" class="export__title">Your export is ready</h2>
        <p class="export__muted">
          {#if current.bytes !== null}It&rsquo;s {formatSize(current.bytes)}.{/if}
          {#if current.expiresAt !== null}
            It waits here until {formatTime(current.expiresAt)}, then it&rsquo;s deleted. It
            downloads once.
          {/if}
        </p>
        <div class="export__actions">
          <Button variant="outline" onclick={startOver}>Start a new export</Button>
          <Button icon={Download} onclick={() => current !== null && void download(current)}>
            Download export
          </Button>
        </div>
      </section>
    {:else}
      <section class="export__card" aria-labelledby="export-included-title">
        <h2 id="export-included-title" class="export__title">What&rsquo;s included</h2>
        {#if loadError !== null}
          <Callout tone="error" role="alert" title={loadError}>
            {#snippet actions()}
              <Button variant="outline" size="sm" onclick={() => void load()}>Try again</Button>
            {/snippet}
          </Callout>
        {:else if estimate === null}
          <div class="export__loading" aria-busy="true">
            <Skeleton width="70%" height="16px" />
            <Skeleton width="55%" height="16px" />
            <Skeleton width="62%" height="16px" />
          </div>
        {:else}
          <ul class="export__list">
            {#each includedLines(estimate.counts) as line (line)}
              <li>{line}</li>
            {/each}
          </ul>
          <p class="export__muted">
            Sessions, sign-in tokens and the site&rsquo;s secrets are never included. Images that
            come with the site aren&rsquo;t uploads, so they&rsquo;re left out.
          </p>
        {/if}
      </section>

      <section class="export__card" aria-labelledby="export-options-title">
        <h2 id="export-options-title" class="export__title">Options</h2>
        <div class="export__options">
          <Checkbox
            bind:checked={options.includeMedia}
            label="Include uploaded images"
            description={estimate === null ? undefined : mediaDescription(estimate)}
          />
          <Checkbox
            bind:checked={options.includeAudit}
            label="Include the audit log"
            description={estimate === null
              ? "Every change made in the portal. It can be large."
              : auditDescription(estimate)}
          />
        </div>
        <p class="export__estimate" aria-live="polite">
          Estimated download:
          <strong>{size === null ? "measuring" : `about ${formatSize(size)}`}</strong>
        </p>
      </section>

      <section class="export__card" aria-labelledby="export-password-title">
        <h2 id="export-password-title" class="export__title">Password</h2>
        <Callout
          tone="warning"
          title={"Keep this password with the file. We don\u2019t store it, so without it the export can\u2019t be opened."}
        />
        <div class="export__fields">
          <Field label="Password" help="At least 12 characters." error={passwordError}>
            <div class="export__secret">
              <TextInput
                bind:value={password}
                bind:ref={passwordInput}
                type={showPassword ? "text" : "password"}
                autocomplete="new-password"
                autocapitalize="off"
                spellcheck={false}
                oninput={() => (serverPasswordError = null)}
              />
              <IconButton
                variant="outline"
                icon={showPassword ? EyeOff : Eye}
                label={showPassword ? "Hide password" : "Show password"}
                aria-pressed={showPassword}
                onclick={() => (showPassword = !showPassword)}
              />
            </div>
          </Field>
          <Field label="Confirm password" error={confirmationError}>
            <div class="export__secret">
              <TextInput
                bind:value={confirmation}
                bind:ref={confirmationInput}
                type={showConfirmation ? "text" : "password"}
                autocomplete="new-password"
                autocapitalize="off"
                spellcheck={false}
              />
              <IconButton
                variant="outline"
                icon={showConfirmation ? EyeOff : Eye}
                label={showConfirmation ? "Hide password" : "Show password"}
                aria-pressed={showConfirmation}
                onclick={() => (showConfirmation = !showConfirmation)}
              />
            </div>
          </Field>
        </div>
        <div class="export__suggest">
          <Button variant="outline" size="sm" icon={KeyRound} onclick={suggest}>
            Suggest a strong password
          </Button>
          {#if suggestion !== null && password === suggestion}
            <div class="export__suggestion">
              <code class="export__code" aria-label="Suggested password">{suggestion}</code>
              <Button variant="subtle" size="sm" icon={Copy} onclick={() => void copySuggestion()}>
                Copy<span class="p-sr-only"> the suggested password</span>
              </Button>
            </div>
          {/if}
        </div>
        <p class="export__muted">
          Open the file with 7-Zip, Keka, The Unarchiver or WinZip. macOS Archive Utility can&rsquo;t
          open it.
        </p>
      </section>

      <div class="export__footer">
        <p class="export__muted">
          {size === null ? "" : `About ${formatSize(size)}, encrypted with AES-256.`}
        </p>
        <Button icon={Download} onclick={() => void review()}>Download export</Button>
      </div>
    {/if}
  </div>

  <Dialog
    bind:open={dialogOpen}
    {title}
    description="It holds:"
    size="sm"
    dismissible={!starting}
  >
    {#if estimate !== null}
      <ul class="export__list export__list--dialog">
        {#each confirmLines(estimate, options) as line (line)}
          <li>{line}</li>
        {/each}
      </ul>
    {/if}
    <p class="export__muted">
      It&rsquo;s prepared in the background, then your browser downloads it. You can download it
      once.
    </p>
    {#if startError !== null}<Callout tone="error" role="alert" title={startError} />{/if}
    {#snippet footer()}
      <Button variant="outline" disabled={starting} onclick={() => (dialogOpen = false)}>
        Cancel
      </Button>
      <Button loading={starting} onclick={() => void start()}>Start download</Button>
    {/snippet}
  </Dialog>
{/if}

<style>
  .export {
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: 16px;
    max-width: 760px;
    margin-top: 28px;
    color: var(--p-text);
    font-family: var(--p-font);
  }
  .export__card {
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

    @media (max-width: 480px) {
      padding: 16px;
    }
  }
  .export__title {
    margin: 0;
    color: var(--p-text);
    font-size: 1.125rem;
    font-weight: 600;
    line-height: 26px;
  }
  .export__muted {
    margin: 0;
    color: var(--p-text-secondary);
    font-size: 0.875rem;
    line-height: 20px;
  }
  .export__list {
    display: block;
    margin: 0;
    padding-left: 20px;
    list-style: disc;
    color: var(--p-text);
    font-size: 0.875rem;
    line-height: 20px;

    & li {
      display: list-item;
    }
    & li + li {
      margin-top: 6px;
    }
  }
  .export__list--dialog {
    margin-bottom: 12px;
  }
  .export__loading {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .export__options {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .export__estimate {
    margin: 0;
    padding-top: 12px;
    border-top: 1px solid var(--p-border-muted);
    color: var(--p-text-secondary);
    font-size: 0.875rem;
    line-height: 20px;

    & strong {
      color: var(--p-text);
      font-weight: 600;
    }
  }
  .export__fields {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 16px;

    @media (max-width: 640px) {
      grid-template-columns: minmax(0, 1fr);
    }
  }
  .export__secret {
    display: flex;
    align-items: center;
    gap: 8px;

    & > :global(.p-input) {
      flex: 1 1 auto;
    }
  }
  .export__suggest {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px 12px;
  }
  .export__suggestion {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .export__code {
    padding: 6px 10px;
    border-radius: var(--p-radius-sm);
    background: var(--p-surface-muted);
    color: var(--p-text);
    font-family: var(--p-mono);
    font-size: 0.875rem;
    line-height: 20px;
    overflow-wrap: anywhere;
    user-select: all;
  }
  .export__footer {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: flex-end;
    gap: 12px 16px;

    @media (max-width: 480px) {
      & > :global(.p-button) {
        width: 100%;
      }
    }
  }
  .export__actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
  }
  .export__bar {
    position: relative;
    height: 8px;
    overflow: hidden;
    border-radius: var(--p-radius-pill);
    background: var(--p-surface-strong);
  }
  .export__bar-fill {
    position: absolute;
    inset: 0 auto 0 0;
    width: 0;
    border-radius: inherit;
    background: var(--p-focus);
    transition: width var(--p-duration) var(--p-ease);
  }
  .export__bar--waiting .export__bar-fill {
    width: 30%;
    animation: export-waiting 1.4s var(--p-ease) infinite;

    @media (prefers-reduced-motion: reduce) {
      width: 100%;
      animation: none;
      opacity: 0.35;
    }
  }
  @keyframes export-waiting {
    from {
      transform: translateX(-100%);
    }
    to {
      transform: translateX(340%);
    }
  }
</style>
