import { useMemo, useState } from "react";
import { Check } from "lucide-react";
import { useT } from "../../lib/i18n";
import { textContent } from "../../lib/llamaClient";
import { sendFirst } from "../../lib/messageQueue";
import { chosenIn, formatAnswers, type Question } from "../../lib/questions";
import { selectTurnRunning, useSessionStore } from "../../store/sessionStore";
import { Button } from "../ui";

/** What the user said after the question, or null while it is still open. */
function selectReply(sessionId: string, messageIndex: number) {
  return (state: ReturnType<typeof useSessionStore.getState>): string | null => {
    const messages = state.sessions.find((session) => session.id === sessionId)?.messages ?? [];
    for (let i = messageIndex + 1; i < messages.length; i += 1) {
      if (messages[i].role === "user") return textContent(messages[i].content);
    }
    return null;
  };
}

/**
 * A question from the agent, answered with a click. The answer is sent as an
 * ordinary message, so typing one instead works just as well.
 */
export default function QuestionCard({ questions, sessionId, messageIndex }: {
  questions: Question[];
  sessionId: string;
  messageIndex: number;
}) {
  const { t } = useT();
  const running = useSessionStore(selectTurnRunning(sessionId));
  const reply = useSessionStore(selectReply(sessionId, messageIndex));
  const [picked, setPicked] = useState<number[][]>([]);
  const answered = useMemo(
    () => (reply === null ? null : questions.map((question) => chosenIn(reply, question))),
    [questions, reply],
  );
  const chosen = answered ?? questions.map((_, i) => picked[i] ?? []);
  const open = answered === null && !running;
  const sendsAtOnce = questions.length === 1 && !questions[0].multiple;

  const send = (choices: number[][]) => sendFirst(sessionId, formatAnswers(questions, choices));
  const pick = (questionIndex: number, option: number) => {
    const next = chosen.map((options, i) => {
      if (i !== questionIndex) return options;
      if (!questions[i].multiple) return [option];
      return options.includes(option) ? options.filter((other) => other !== option) : [...options, option].sort((a, b) => a - b);
    });
    setPicked(next);
    if (sendsAtOnce) send(next);
  };

  return (
    <div className="not-prose my-3 rounded-xl border border-border bg-surface p-3">
      {questions.map((question, i) => (
        <fieldset key={i} disabled={!open} className="mb-3 min-w-0 last:mb-0">
          <legend className="mb-2 text-sm font-medium text-foreground">{question.text}</legend>
          <div className="flex flex-col gap-1.5">
            {question.options.map((option, j) => {
              const selected = chosen[i].includes(j);
              return (
                <button
                  key={j}
                  type="button"
                  aria-pressed={selected}
                  onClick={() => pick(i, j)}
                  className={`flex w-full items-start gap-2 rounded-lg border px-3 py-2 text-left text-sm transition-colors duration-150 enabled:cursor-pointer enabled:hover:border-accent disabled:cursor-default ${
                    selected ? "border-accent bg-accent-soft" : "border-border bg-background"
                  } ${open || selected ? "" : "opacity-60"}`}
                >
                  <span className="min-w-0 flex-1 break-words">
                    <span className="block text-foreground">{option.label}</span>
                    {option.description && <span className="block text-xs text-muted">{option.description}</span>}
                  </span>
                  {selected && <Check size={14} className="mt-0.5 shrink-0 text-accent" aria-hidden />}
                </button>
              );
            })}
          </div>
        </fieldset>
      ))}
      {open && (
        <div className="mt-2 flex items-center justify-between gap-3">
          <p className="text-xs text-faint">{t("QuestionCard.typeInstead")}</p>
          {!sendsAtOnce && (
            <Button size="sm" variant="primary" disabled={chosen.some((options) => options.length === 0)} onClick={() => send(chosen)}>
              {t("QuestionCard.send")}
            </Button>
          )}
        </div>
      )}
    </div>
  );
}
