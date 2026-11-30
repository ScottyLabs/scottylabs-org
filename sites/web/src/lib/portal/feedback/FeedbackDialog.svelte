<script lang="ts">
  // The Feedback dialog, a bottom sheet on phones: choose Report a bug, Request a feature or Leave a
  // comment, then a title and a description, for bug reports an optional screenshot (paste, drop
  // or choose a file), and what is sent with it, each with a checkbox. Closing it keeps the draft:
  // in memory while the portal is open, and in this tab for its writer (kept-changes.ts) across a
  // reload, until it is sent. The service checks everything again (routes/feedback.rs).
  import { onDestroy, tick, untrack } from "svelte";
  import { MediaQuery } from "svelte/reactivity";
  import { version } from "$app/env";
  import { page } from "$app/state";
  import Bug from "@lucide/svelte/icons/bug";
  import Lightbulb from "@lucide/svelte/icons/lightbulb";
  import MessageSquare from "@lucide/svelte/icons/message-square";
  import Trash2 from "@lucide/svelte/icons/trash-2";
  import { isApiError, post } from "../../api/client.ts";
  import type { FeedbackInput, FeedbackItemResponse, FeedbackKind } from "../../api/types.ts";
  import Dropzone from "../../media/Dropzone.svelte";
  import { characterCount } from "../content-export.ts";
  import {
    ATTACH_EVERYTHING,
    type AttachChoices,
    type CapturedContext,
    DRAFT_KEY,
    FEEDBACK_KINDS,
    FEEDBACK_PATH,
    type FeedbackDraft,
    KIND_COPY,
    MAX_TEXT_CHARS,
    MAX_TITLE_CHARS,
    SENT_MESSAGE,
    attachLines,
    captureContext,
    contextToSend,
    draftIsEmpty,
    draftProblems,
    feedbackPath,
    formatBytes,
    isDraft,
    screenshotProblem,
  } from "../feedback.ts";
  import { forgetChanges, keepChanges, keptChanges } from "../kept-changes.ts";
  import { getPortalSession } from "../session.svelte.ts";
  import { getToasts } from "../toasts.svelte.ts";
  import Button from "../ui/Button.svelte";
  import Callout from "../ui/Callout.svelte";
  import Checkbox from "../ui/Checkbox.svelte";
  import Field from "../ui/Field.svelte";
  import Modal from "../ui/Modal.svelte";
  import TextArea from "../ui/TextArea.svelte";
  import TextInput from "../ui/TextInput.svelte";
  import { getFeedbackDialog } from "./dialog.svelte.ts";

  const dialog = getFeedbackDialog();
  const session = getPortalSession();
  const toasts = getToasts();
  const phone = new MediaQuery("(max-width: 600px)", false);

  const uid = $props.id();
  const formId = `feedback-form-${uid}`;
  const kindErrorId = `feedback-kind-error-${uid}`;
  const screenshotHelpId = `feedback-screenshot-help-${uid}`;
  const screenshotErrorId = `feedback-screenshot-error-${uid}`;
  const KIND_ICONS = { bug: Bug, feature: Lightbulb, comment: MessageSquare } as const;

  let kind = $state<FeedbackKind | null>(null);
  let title = $state("");
  let description = $state("");
  let attach = $state<AttachChoices>({ ...ATTACH_EVERYTHING });
  let captured = $state.raw<CapturedContext>({
    page: null,
    browser: null,
    os: null,
    screen: null,
    window: null,
    build: null,
  });
  let screenshot = $state.raw<{ file: File; url: string } | null>(null);
  let errors = $state<Record<string, string | undefined>>({});
  let formError = $state<string | null>(null);
  let sending = $state(false);
  /** The draft came back from an earlier visit. */
  let restored = $state(false);
  /** Set once the dialog has opened and looked for a kept draft; nothing is kept or forgotten before, so a kept draft survives until it can be put back. */
  let ready = $state(false);
  let announcement = $state("");

  let kindInputs = $state<HTMLInputElement[]>([]);
  let titleInput = $state<HTMLInputElement | null>(null);
  let descriptionInput = $state<HTMLTextAreaElement | null>(null);
  let screenshotArea = $state<HTMLElement | null>(null);
  let attachArea = $state<HTMLElement | null>(null);

  const copy = $derived(kind === null ? null : KIND_COPY[kind]);
  const lines = $derived(attachLines(captured));

  function current(): FeedbackDraft {
    return { kind, title, description, attach: { ...attach } };
  }

  function apply(draft: FeedbackDraft): void {
    kind = draft.kind;
    title = draft.title;
    description = draft.description;
    attach = { ...draft.attach };
  }

  // Each time it opens: what would be attached, from the page it was opened on, and a draft kept
  // in this tab when there is none in memory.
  let wasOpen = false;
  $effect(() => {
    const open = dialog.open;
    untrack(() => {
      if (open && !wasOpen) opened();
      wasOpen = open;
    });
  });

  function opened(): void {
    captured = captureContext({
      pathname: page.url.pathname,
      userAgent: navigator.userAgent,
      screen: { width: screen.width, height: screen.height },
      window: { width: window.innerWidth, height: window.innerHeight },
      build: version,
    });
    formError = null;
    const userId = session.me?.user.id ?? null;
    if (userId !== null && draftIsEmpty(current())) {
      const kept = keptChanges(DRAFT_KEY, userId, isDraft);
      if (kept !== null && !draftIsEmpty(kept.value)) {
        apply(kept.value);
        restored = true;
      }
    }
    ready = true;
  }

  // Whatever is typed is kept in the tab for its writer, so a reload does not lose it.
  $effect(() => {
    const draft = current();
    const userId = session.me?.user.id ?? null;
    if (!ready) return;
    untrack(() => {
      if (userId === null) return;
      if (draftIsEmpty(draft)) forgetChanges(DRAFT_KEY);
      else keepChanges(DRAFT_KEY, { userId, base: "", value: draft });
    });
  });

  function clearScreenshot(): void {
    if (screenshot !== null) URL.revokeObjectURL(screenshot.url);
    screenshot = null;
  }

  onDestroy(clearScreenshot);

  function startOver(): void {
    apply({ kind: null, title: "", description: "", attach: { ...ATTACH_EVERYTHING } });
    clearScreenshot();
    errors = {};
    formError = null;
    restored = false;
    forgetChanges(DRAFT_KEY);
    void tick().then(() => kindInputs[0]?.focus());
  }

  function attachFile(file: File, how: "pasted" | "chosen"): void {
    const problem = screenshotProblem(file);
    if (problem !== null) {
      errors = { ...errors, screenshot: problem };
      announcement = problem;
      return;
    }
    clearScreenshot();
    screenshot = { file, url: URL.createObjectURL(file) };
    errors = { ...errors, screenshot: undefined };
    announcement = how === "pasted" ? "Screenshot pasted." : "Screenshot attached.";
  }

  async function removeScreenshot(): Promise<void> {
    clearScreenshot();
    errors = { ...errors, screenshot: undefined };
    announcement = "Screenshot removed.";
    await tick();
    screenshotArea?.querySelector("button")?.focus();
  }

  /** An image on the clipboard, unless the paste is text going into a text field. */
  function pastedImage(event: ClipboardEvent): File | null {
    const data = event.clipboardData;
    if (data === null) return null;
    const target = event.target;
    const typing =
      target instanceof HTMLTextAreaElement ||
      (target instanceof HTMLInputElement && target.type !== "checkbox" && target.type !== "radio");
    if (typing && data.types.includes("text/plain")) return null;
    for (const item of Array.from(data.items)) {
      if (item.kind !== "file" || !item.type.startsWith("image/")) continue;
      const file = item.getAsFile();
      if (file !== null) return file;
    }
    return null;
  }

  function onpaste(event: ClipboardEvent): void {
    if (kind !== "bug") return;
    const file = pastedImage(event);
    if (file === null) return;
    event.preventDefault();
    attachFile(file, "pasted");
  }

  // Enter in the title moves on to the description instead of sending half a report.
  function ontitlekeydown(event: KeyboardEvent): void {
    if (event.key !== "Enter" || event.isComposing) return;
    event.preventDefault();
    descriptionInput?.focus();
  }

  async function focusFirstProblem(): Promise<void> {
    await tick();
    if (errors.kind !== undefined) kindInputs[0]?.focus();
    else if (errors.title !== undefined) titleInput?.focus();
    else if (errors.description !== undefined) descriptionInput?.focus();
    else if (errors.screenshot !== undefined) screenshotArea?.querySelector("button")?.focus();
    else if (errors.context !== undefined) attachArea?.querySelector("input")?.focus();
  }

  /** The service's answer, under the fields it names. */
  function showRefusal(error: unknown): void {
    if (!isApiError(error)) {
      formError = "We couldn\u2019t send it. Check your connection and try again.";
      return;
    }
    const next: Record<string, string | undefined> = {};
    for (const [field, message] of Object.entries(error.fields)) {
      if (field.startsWith("context.")) next.context ??= message;
      else next[field] = message;
    }
    if (
      screenshot !== null &&
      (error.code === "payload_too_large" || error.code === "unsupported_media_type")
    ) {
      next.screenshot = error.message;
    }
    if (Object.keys(next).length === 0) formError = error.message;
    errors = next;
  }

  async function send(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    if (sending) return;
    formError = null;
    const draft = current();
    const problems = draftProblems(draft);
    errors = { ...problems, screenshot: errors.screenshot };
    if (Object.values(errors).some((message) => message !== undefined) || draft.kind === null) {
      await focusFirstProblem();
      return;
    }
    const input: FeedbackInput = {
      kind: draft.kind,
      title: draft.title.trim(),
      description: draft.description.trim(),
      context: contextToSend(captured, draft.attach),
    };
    const form = new FormData();
    form.append("item", JSON.stringify(input));
    if (draft.kind === "bug" && screenshot !== null) {
      form.append("screenshot", screenshot.file, screenshot.file.name || "screenshot.png");
    }
    sending = true;
    let sent: FeedbackItemResponse;
    try {
      sent = await post<FeedbackItemResponse>("/feedback", form);
    } catch (error) {
      sending = false;
      showRefusal(error);
      if (formError === null) await focusFirstProblem();
      return;
    }
    sending = false;
    startOverQuietly();
    dialog.markSent(sent.item.id);
    dialog.close();
    toasts.success(SENT_MESSAGE, { label: "View", href: feedbackPath(sent.item.id) });
  }

  function startOverQuietly(): void {
    apply({ kind: null, title: "", description: "", attach: { ...ATTACH_EVERYTHING } });
    clearScreenshot();
    errors = {};
    formError = null;
    restored = false;
    forgetChanges(DRAFT_KEY);
  }

  function onkindchange(): void {
    errors = { ...errors, kind: undefined };
  }
</script>

<Modal
  bind:open={dialog.open}
  variant={phone.current ? "sheet" : "dialog"}
  size="lg"
  title="Send feedback"
  description={"It goes to the team that runs the portal. You can follow it, and their replies, in My feedback."}
  dismissible={!sending}
>
  <form id={formId} class="fb" novalidate onsubmit={send} {onpaste}>
    {#if restored}
      <Callout tone="info" title={"We kept what you started earlier."}>
        {#snippet actions()}
          <Button variant="outline" size="sm" onclick={startOver}>Start over</Button>
        {/snippet}
      </Callout>
    {/if}

    <fieldset class="fb__kinds" aria-describedby={errors.kind ? kindErrorId : undefined}>
      <legend class="fb__legend">What would you like to send?</legend>
      <div class="fb__options">
        {#each FEEDBACK_KINDS as option, index (option)}
          {@const Icon = KIND_ICONS[option]}
          <label class={["fb__kind", kind === option && "fb__kind--selected"]}>
            <input
              bind:this={kindInputs[index]}
              class="fb__radio"
              type="radio"
              name={`feedback-kind-${uid}`}
              value={option}
              bind:group={kind}
              onchange={onkindchange}
              aria-labelledby={`feedback-kind-${uid}-${option}`}
              aria-describedby={`feedback-kind-${uid}-${option}-summary`}
            />
            <span class="fb__kind-icon"><Icon size={20} strokeWidth={1.75} aria-hidden="true" /></span>
            <span class="fb__kind-text">
              <span id={`feedback-kind-${uid}-${option}`} class="fb__kind-title">{KIND_COPY[option].action}</span>
              <span id={`feedback-kind-${uid}-${option}-summary`} class="fb__kind-summary">
                {KIND_COPY[option].summary}
              </span>
            </span>
          </label>
        {/each}
      </div>
      <p id={kindErrorId} class="fb__error" aria-live="polite">{errors.kind ?? ""}</p>
    </fieldset>

    {#if copy !== null}
      <Field
        label="Title"
        error={errors.title}
        counter={{ length: characterCount(title.trim()), max: MAX_TITLE_CHARS }}
        required
      >
        <TextInput
          bind:value={title}
          bind:ref={titleInput}
          placeholder={copy.titlePlaceholder}
          autocomplete="off"
          enterkeyhint="next"
          maxlength={MAX_TITLE_CHARS + 40}
          oninput={() => (errors = { ...errors, title: undefined })}
          onkeydown={ontitlekeydown}
        />
      </Field>

      <Field
        label={copy.descriptionLabel}
        help={copy.descriptionHelp}
        error={errors.description}
        counter={{ length: characterCount(description.trim()), max: MAX_TEXT_CHARS }}
        required
      >
        <TextArea
          bind:value={description}
          bind:ref={descriptionInput}
          rows={phone.current ? 4 : 6}
          oninput={() => (errors = { ...errors, description: undefined })}
        />
      </Field>

      {#if kind === "bug"}
        <div class="fb__shot" bind:this={screenshotArea}>
          <p class="fb__label">Screenshot <span class="fb__optional">(optional)</span></p>
          {#if screenshot === null}
            <Dropzone
              title="Drop a screenshot here"
              hint="PNG, JPEG or WebP, up to 5 MB. You can also paste one."
              buttonLabel="Choose a file"
              describedBy={errors.screenshot ? `${screenshotHelpId} ${screenshotErrorId}` : screenshotHelpId}
              onfiles={(files) => {
                const [file] = files;
                if (file !== undefined) attachFile(file, "chosen");
              }}
            />
            <p id={screenshotHelpId} class="fb__hint">
              To paste, copy a screenshot, then press Ctrl+V (Cmd+V on a Mac) anywhere in this form.
              We remove any hidden details, such as location, before keeping it.
            </p>
          {:else}
            <figure class="fb__preview">
              <img src={screenshot.url} alt="Your screenshot" />
              <figcaption class="fb__preview-caption">
                <span class="fb__preview-name">{screenshot.file.name || "Pasted image"}</span>
                <span class="fb__preview-size">{formatBytes(screenshot.file.size)}</span>
              </figcaption>
            </figure>
            <Button variant="outline" size="sm" icon={Trash2} onclick={() => void removeScreenshot()}>
              Remove screenshot
            </Button>
          {/if}
          <p id={screenshotErrorId} class="fb__error" aria-live="polite">{errors.screenshot ?? ""}</p>
          <p class="p-sr-only" role="status">{announcement}</p>
        </div>
      {/if}

      {#if lines.length > 0}
        <fieldset class="fb__attach" bind:this={attachArea}>
          <legend class="fb__legend">Sent with it</legend>
          <p class="fb__hint fb__hint--top">
            It helps us see what you saw. Untick anything you&rsquo;d rather not share.
          </p>
          <div class="fb__attach-list">
            {#each lines as line (line.group)}
              <Checkbox bind:checked={attach[line.group]} label={line.label} description={line.value} />
            {/each}
          </div>
          <p class="fb__error" aria-live="polite">{errors.context ?? ""}</p>
        </fieldset>
      {/if}

      {#if formError !== null}
        <Callout tone="error" role="alert" title={formError} />
      {/if}

      <p class="fb__follow">
        See what you&rsquo;ve sent, and the replies, in
        <a href={FEEDBACK_PATH} onclick={() => dialog.close()}>My feedback</a>.
      </p>
    {/if}
  </form>
  {#snippet footer()}
    <Button variant="outline" disabled={sending} onclick={() => dialog.close()}>Cancel</Button>
    {#if copy !== null}
      <Button type="submit" form={formId} loading={sending}>{copy.send}</Button>
    {/if}
  {/snippet}
</Modal>

<style>
  .fb {
    display: flex;
    flex-direction: column;
    gap: 20px;
    min-width: 0;
    color: var(--p-text);
    font-family: var(--p-font);
  }
  .fb__kinds,
  .fb__attach {
    min-width: 0;
    margin: 0;
    padding: 0;
    border: 0;
  }
  .fb__legend,
  .fb__label {
    margin: 0 0 10px;
    padding: 0;
    color: var(--p-text);
    font-size: 0.8125rem;
    font-weight: 500;
    line-height: 16px;
  }
  .fb__optional {
    color: var(--p-text-tertiary);
    font-weight: 400;
  }
  .fb__options {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 10px;
  }
  .fb__kind {
    position: relative;
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
    padding: 14px;
    border: 1px solid var(--p-border);
    border-radius: var(--p-radius-lg);
    background: var(--p-surface);
    color: var(--p-text);
    cursor: pointer;
    transition:
      background-color var(--p-duration) var(--p-ease),
      border-color var(--p-duration) var(--p-ease),
      box-shadow var(--p-duration) var(--p-ease);

    &:hover {
      border-color: #b8b8b8;
      background: var(--p-surface-muted);
    }
    &:has(.fb__radio:focus-visible) {
      outline: 2px solid var(--p-focus);
      outline-offset: 2px;
    }
  }
  .fb__kind--selected,
  .fb__kind--selected:hover {
    border-color: var(--p-inverse);
    background: var(--p-surface);
    box-shadow: inset 0 0 0 1px var(--p-inverse);
  }
  .fb__radio {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    margin: 0;
    opacity: 0;
    cursor: pointer;
  }
  .fb__kind-icon {
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    border-radius: 10px;
    background: var(--p-surface-muted);
    color: var(--p-text);
  }
  .fb__kind--selected .fb__kind-icon {
    background: var(--p-inverse);
    color: var(--p-on-inverse);
  }
  .fb__kind-text {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .fb__kind-title {
    font-size: 0.9375rem;
    font-weight: 500;
    line-height: 20px;
  }
  .fb__kind-summary {
    color: var(--p-text-secondary);
    font-size: 0.8125rem;
    line-height: 18px;
  }
  .fb__error {
    margin: 8px 0 0;
    color: var(--p-danger-text);
    font-size: 0.8125rem;
    line-height: 18px;

    &:empty {
      display: none;
    }
  }
  .fb__shot {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
    min-width: 0;

    & .fb__label {
      margin: 0;
    }
  }
  .fb__hint {
    margin: 0;
    color: var(--p-text-tertiary);
    font-size: 0.75rem;
    line-height: 16px;
  }
  .fb__hint--top {
    margin: -4px 0 12px;
  }
  .fb__preview {
    box-sizing: border-box;
    display: flex;
    flex-direction: column;
    gap: 8px;
    width: 100%;
    margin: 0;
    padding: 10px;
    border: 1px solid var(--p-border);
    border-radius: var(--p-radius);
    background: var(--p-surface-muted);

    & img {
      display: block;
      width: 100%;
      max-height: 220px;
      object-fit: contain;
      border-radius: 6px;
      background: var(--p-surface);
    }
  }
  .fb__preview-caption {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 4px 12px;
    color: var(--p-text-secondary);
    font-size: 0.75rem;
    line-height: 16px;
  }
  .fb__preview-name {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .fb__attach-list {
    display: flex;
    flex-direction: column;
    gap: 12px;

    & :global(.p-check__description) {
      overflow-wrap: anywhere;
    }
  }
  .fb__follow {
    margin: 0;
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

  @media (max-width: 600px) {
    .fb__options {
      grid-template-columns: minmax(0, 1fr);
      gap: 8px;
    }
    .fb__kind {
      flex-direction: row;
      align-items: flex-start;
      gap: 12px;
      padding: 12px;
    }
    .fb__kind-icon {
      flex: none;
      width: 32px;
      height: 32px;
    }
  }
</style>
