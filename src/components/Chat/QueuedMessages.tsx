import { ArrowUp, Paperclip, Pencil, X } from "lucide-react";
import { useT } from "../../lib/i18n";
import { sendQueuedNow } from "../../lib/messageQueue";
import { selectQueue, useMessageQueueStore, type QueuedMessage } from "../../store/messageQueueStore";
import { IconButton } from "../ui";

/**
 * Messages waiting for the agent to finish. While nothing is running they stay
 * here until the user sends one: the turn before them was stopped, failed, or
 * asked something.
 */
export function QueuedMessages({ sessionId, running, starting, canEdit, onEdit }: {
  sessionId: string;
  running: boolean;
  starting?: boolean;
  /** Whether the composer is empty. Editing would overwrite what is in it. */
  canEdit: boolean;
  onEdit: (message: QueuedMessage) => void;
}) {
  const { t } = useT();
  const queue = useMessageQueueStore(selectQueue(sessionId));
  if (queue.length === 0) return null;

  return (
    <section aria-label={t("QueuedMessages.heading")} className="mx-auto mb-2 max-w-3xl rounded-xl border border-border bg-surface px-3 py-2">
      <p role="status" className="mb-1 text-[11px] text-faint">
        {starting ? t("ModelCard.statusStarting") : running ? t("QueuedMessages.waiting") : t("QueuedMessages.paused")}
      </p>
      <ul className="flex max-h-32 flex-col gap-0.5 overflow-y-auto">
        {queue.map((message) => (
          <li key={message.id} className="flex items-center gap-1 text-sm text-foreground">
            <span className="min-w-0 flex-1 truncate" title={message.text}>{message.text.trim()}</span>
            {message.attachments.length > 0 && (
              <span className="flex shrink-0 items-center gap-0.5 text-[11px] text-faint">
                <Paperclip size={11} aria-hidden />
                {message.attachments.length}
              </span>
            )}
            <IconButton
              size="sm"
              variant="ghost"
              aria-label={running ? t("QueuedMessages.stopAndSend") : t("QueuedMessages.send")}
              title={running ? t("QueuedMessages.stopAndSend") : t("QueuedMessages.send")}
              disabled={starting}
              onClick={() => sendQueuedNow(sessionId, message.id)}
            >
              <ArrowUp size={13} />
            </IconButton>
            <IconButton
              size="sm"
              variant="ghost"
              disabled={!canEdit}
              aria-label={t("QueuedMessages.edit")}
              title={canEdit ? t("QueuedMessages.edit") : t("QueuedMessages.editBlocked")}
              onClick={() => onEdit(message)}
            >
              <Pencil size={12} />
            </IconButton>
            <IconButton
              size="sm"
              variant="ghost"
              aria-label={t("QueuedMessages.remove")}
              title={t("QueuedMessages.remove")}
              onClick={() => useMessageQueueStore.getState().remove(sessionId, message.id)}
            >
              <X size={13} />
            </IconButton>
          </li>
        ))}
      </ul>
    </section>
  );
}
