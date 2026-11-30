// The Feedback dialog, shared through Svelte context: the portal layout creates it and renders the dialog once, the shell's Feedback buttons and the My feedback page open it, and lists load again after something is sent.

import { createContext } from "svelte";

export class FeedbackDialog {
  open = $state(false);
  /** Goes up by one each time feedback is sent, so open lists can load again. */
  sentCount = $state(0);
  /** The id of the item sent last. */
  lastSentId = $state<string | null>(null);

  show(): void {
    this.open = true;
  }

  close(): void {
    this.open = false;
  }

  /** Called by the dialog once the service has the item. */
  markSent(id: string): void {
    this.lastSentId = id;
    this.sentCount += 1;
  }
}

const [getFeedbackDialogContext, setFeedbackDialogContext] = createContext<FeedbackDialog>();

/** The dialog. Available in every component inside the portal shell. */
export function getFeedbackDialog(): FeedbackDialog {
  return getFeedbackDialogContext();
}

export function setFeedbackDialog(dialog: FeedbackDialog): FeedbackDialog {
  return setFeedbackDialogContext(dialog);
}
