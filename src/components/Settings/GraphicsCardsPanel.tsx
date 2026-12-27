import { useCallback, useEffect, useRef, useState } from "react";
import { RefreshCw } from "lucide-react";
import {
  chooseGraphicsCards,
  graphicsCardsStatus,
  MAX_SHARE,
  sharePercent,
  toggleCard,
  withShares,
  type ChosenCard,
  type GraphicsCardsStatus,
} from "../../lib/graphicsCards";
import { errorMessage } from "../../lib/errors";
import { formatBytes } from "../../lib/format";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";
import { Button, IconButton } from "../ui";

/** Nothing to decide: the engine uses the only card there is anyway. */
export function hasCardChoice(status: GraphicsCardsStatus): boolean {
  return !status.usedWithoutChoice || status.cards.length > 1 || status.choice.cards.length > 0;
}

export function GraphicsCardsPanel() {
  const { t } = useT();
  const [status, setStatus] = useState<GraphicsCardsStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  /** Answers can overtake each other; only the last question's counts. */
  const latest = useRef(0);

  const ask = useCallback((question: Promise<GraphicsCardsStatus>) => {
    const number = ++latest.current;
    setBusy(true);
    setError(null);
    question
      .then((answer) => number === latest.current && setStatus(answer))
      .catch((reason: unknown) => number === latest.current && setError(errorMessage(reason)))
      .finally(() => number === latest.current && setBusy(false));
  }, []);

  useEffect(() => {
    ask(graphicsCardsStatus(false));
    return () => {
      latest.current += 1;
    };
  }, [ask]);

  if (!status || !hasCardChoice(status)) return null;

  const chosen = status.choice.cards;
  const ownShares = chosen.some((card) => card.share != null);
  const choose = (cards: ChosenCard[]) => ask(chooseGraphicsCards(cards));
  const setShare = (name: string, value: string) => {
    const share = Number(value);
    if (!Number.isInteger(share) || share < 1 || share > MAX_SHARE) return;
    if (chosen.find((card) => card.name === name)?.share === share) return;
    choose(chosen.map((card) => (card.name === name ? { ...card, share } : card)));
  };
  const problem = error ?? status.problem;

  return (
    <fieldset
      aria-busy={busy}
      className="mb-1 flex flex-col gap-2 rounded-lg border border-border bg-background px-3 py-2.5"
    >
      <legend className="sr-only">{t("GraphicsCardsPanel.title")}</legend>
      <div className="flex items-start gap-2">
        <div className="min-w-0 flex-1">
          <p aria-hidden="true" className="text-sm font-medium text-foreground">
            {t("GraphicsCardsPanel.title")}
          </p>
          <p className="text-xs text-faint">{t("GraphicsCardsPanel.description")}</p>
        </div>
        <IconButton
          size="sm"
          aria-label={t("GraphicsCardsPanel.lookAgain")}
          disabled={busy}
          onClick={() => ask(graphicsCardsStatus(true))}
        >
          <RefreshCw size={14} aria-hidden="true" />
        </IconButton>
      </div>

      {status.cards.map((card) => {
        const own = chosen.find((entry) => entry.name === card.name);
        return (
          <div key={card.name} className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <label className="flex min-w-0 flex-1 cursor-pointer items-start gap-2 text-sm text-foreground">
              <input
                type="checkbox"
                checked={own != null}
                disabled={busy}
                onChange={() => choose(toggleCard(status, card))}
                className="mt-0.5 accent-accent"
              />
              <span className="min-w-0">
                <span className="block break-words">{card.description}</span>
                <span className="block text-xs text-faint">
                  {t("GraphicsCardsPanel.memory", {
                    name: card.name,
                    total: formatBytes(card.totalMemoryBytes),
                    free: formatBytes(card.freeMemoryBytes),
                  })}
                </span>
              </span>
            </label>
            {own?.share != null && (
              <span className="flex items-center gap-2 text-xs text-muted">
                <input
                  // A new value from the backend replaces what was typed.
                  key={own.share}
                  type="number"
                  min={1}
                  max={MAX_SHARE}
                  step={1}
                  defaultValue={own.share}
                  aria-label={t("GraphicsCardsPanel.shareOf", { card: card.description })}
                  onBlur={(event) => setShare(card.name, event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter") setShare(card.name, event.currentTarget.value);
                  }}
                  className="w-16 rounded-md border border-border bg-surface px-2 py-1 text-foreground"
                />
                {t("GraphicsCardsPanel.percent", { percent: sharePercent(chosen, card.name) })}
              </span>
            )}
          </div>
        );
      })}

      {chosen.length > 1 && (
        <label className="flex cursor-pointer items-start gap-2 text-sm text-foreground">
          <input
            type="checkbox"
            checked={ownShares}
            disabled={busy}
            onChange={(event) => choose(withShares(chosen, event.target.checked))}
            className="mt-0.5 accent-accent"
          />
          <span>
            <span className="block">{t("GraphicsCardsPanel.ownShares")}</span>
            <span className="block text-xs text-faint">{t("GraphicsCardsPanel.ownSharesHint")}</span>
          </span>
        </label>
      )}

      {problem ? (
        <div role="alert" className="flex flex-wrap items-center gap-2 text-xs text-danger">
          <span className="min-w-0 flex-1 break-words">{shownError(problem)}</span>
          {chosen.length > 0 && (
            <Button size="sm" variant="secondary" disabled={busy} onClick={() => choose([])}>
              {t("GraphicsCardsPanel.useNone")}
            </Button>
          )}
        </div>
      ) : ownShares ? null : (
        <p className="text-xs text-muted" aria-live="polite">
          {t(
            status.cards.length === 0
              ? "GraphicsCardsPanel.noCards"
              : chosen.length > 0
                ? "GraphicsCardsPanel.fitted"
                : status.usedWithoutChoice
                  ? "GraphicsCardsPanel.engineDecides"
                  : "GraphicsCardsPanel.onProcessor",
          )}
        </p>
      )}
    </fieldset>
  );
}
