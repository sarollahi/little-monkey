import { useCallback, useId, useState, type KeyboardEvent, type PointerEvent } from "react";

import { axisTicks, type LossPoint } from "../../../../lib/loraTraining";
import { useT } from "../../../../lib/i18n";
import "../../../../lib/i18n/settingsTexts";

/** Until the place is measured. */
const USUAL_WIDTH = 640;
const HEIGHT = 190;
const PLOT = { left: 44, right: 12, top: 10, bottom: 24 };
/** The app's palette for parts of a whole is also its order for series. */
const SERIES = [
  { name: "train", label: "LoraTraining.trainLoss", color: "var(--c-part-1)" },
  { name: "validation", label: "LoraTraining.validationLoss", color: "var(--c-part-2)" },
] as const;

/** Rounds like the axis does, and never shows more than was measured. */
const shown = (value: number | null) => (value == null ? "–" : value.toFixed(3));

export function LossChart({ losses, steps }: { losses: LossPoint[]; steps: number }) {
  const { t } = useT();
  const title = useId();
  const [selected, setSelected] = useState<number | null>(null);
  // Drawn as wide as its place is, so that the numbers keep their size.
  const [width, setWidth] = useState(USUAL_WIDTH);
  const measure = useCallback((place: HTMLDivElement | null) => {
    if (!place || typeof ResizeObserver === "undefined") return;
    // A closed record has no width, and keeps the last one.
    const observer = new ResizeObserver(() => place.clientWidth && setWidth(place.clientWidth));
    observer.observe(place);
    return () => observer.disconnect();
  }, []);
  const values = losses.flatMap((point) => [point.train, point.validation]).filter((value) => value != null);
  if (!values.length) return null;

  const ticks = axisTicks(values);
  const [low, high] = [ticks[0], ticks[ticks.length - 1]];
  const x = (step: number) => PLOT.left + (step / Math.max(steps, 1)) * (width - PLOT.left - PLOT.right);
  const y = (value: number) => PLOT.top + ((high - value) / (high - low)) * (HEIGHT - PLOT.top - PLOT.bottom);
  const line = (name: "train" | "validation") =>
    losses
      .filter((point) => point[name] != null)
      .map((point, index) => `${index ? "L" : "M"}${x(point.step).toFixed(1)},${y(point[name] ?? 0).toFixed(1)}`)
      .join("");
  const point = selected == null ? undefined : losses[Math.min(selected, losses.length - 1)];

  function follow(event: PointerEvent<SVGSVGElement>) {
    const box = event.currentTarget.getBoundingClientRect();
    if (!box.width) return;
    const at = ((event.clientX - box.left) / box.width) * width;
    const distances = losses.map((candidate) => Math.abs(x(candidate.step) - at));
    setSelected(distances.indexOf(Math.min(...distances)));
  }

  function move(event: KeyboardEvent<SVGSVGElement>) {
    const by = { ArrowLeft: -1, ArrowRight: 1 }[event.key];
    if (!by) return;
    event.preventDefault();
    setSelected((now) => Math.max(0, Math.min(losses.length - 1, (now ?? losses.length - (by < 0 ? 0 : 1)) + by)));
  }

  return (
    <figure className="flex min-w-0 flex-col gap-2">
      <figcaption className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted">
        <span id={title} className="font-medium text-foreground">{t("LoraTraining.loss")}</span>
        {SERIES.map((series) => (
          <span key={series.name} className="inline-flex items-center gap-1.5">
            <span aria-hidden="true" className="h-0.5 w-4 rounded-full" style={{ background: series.color }} />
            {t(series.label)}
          </span>
        ))}
      </figcaption>
      <div ref={measure} className="relative">
        <svg
          viewBox={`0 0 ${width} ${HEIGHT}`}
          className="block w-full rounded-md focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent"
          role="img"
          aria-labelledby={title}
          tabIndex={0}
          onPointerMove={follow}
          onPointerLeave={() => setSelected(null)}
          onBlur={() => setSelected(null)}
          onKeyDown={move}
        >
          {ticks.map((tick) => (
            <g key={tick}>
              <line x1={PLOT.left} x2={width - PLOT.right} y1={y(tick)} y2={y(tick)} stroke="var(--c-border)" />
              <text x={PLOT.left - 6} y={y(tick)} dy="0.32em" textAnchor="end" fontSize="11" fill="var(--c-muted)">{tick}</text>
            </g>
          ))}
          <text x={PLOT.left} y={HEIGHT - 6} fontSize="11" fill="var(--c-muted)">0</text>
          <text x={width - PLOT.right} y={HEIGHT - 6} textAnchor="end" fontSize="11" fill="var(--c-muted)">
            {t("LoraTraining.stepNumber", { step: steps })}
          </text>
          {point && (
            <line x1={x(point.step)} x2={x(point.step)} y1={PLOT.top} y2={HEIGHT - PLOT.bottom} stroke="var(--c-border-strong)" />
          )}
          {SERIES.map((series) => (
            <path key={series.name} d={line(series.name)} fill="none" stroke={series.color} strokeWidth="2" strokeLinejoin="round" strokeLinecap="round" />
          ))}
          {/* The held-back examples are tested a few times only, so each time is marked. */}
          {losses.map((loss) => loss.validation != null && (
            <circle key={loss.step} cx={x(loss.step)} cy={y(loss.validation)} r="4" fill="var(--c-part-2)" stroke="var(--c-background)" strokeWidth="2" />
          ))}
          {point?.train != null && (
            <circle cx={x(point.step)} cy={y(point.train)} r="4" fill="var(--c-part-1)" stroke="var(--c-background)" strokeWidth="2" />
          )}
        </svg>
        {point && (
          <div
            role="status"
            className="pointer-events-none absolute top-0 max-w-[47%] rounded-md border border-border bg-surface px-2.5 py-1.5 text-xs shadow-md"
            style={x(point.step) > width / 2 ? { right: width - x(point.step) + 8 } : { left: x(point.step) + 8 }}
          >
            <p className="text-muted">{t("LoraTraining.stepNumber", { step: point.step })}</p>
            {SERIES.map((series) => point[series.name] != null && (
              <p key={series.name} className="flex items-baseline gap-1.5">
                <span aria-hidden="true" className="h-0.5 w-3 shrink-0 self-center rounded-full" style={{ background: series.color }} />
                <strong className="tabular-nums text-foreground">{shown(point[series.name])}</strong>
                <span className="text-muted">{t(series.label)}</span>
              </p>
            ))}
          </div>
        )}
      </div>
      <details className="text-xs text-muted">
        <summary className="cursor-pointer">{t("LoraTraining.lossValues")}</summary>
        <div className="mt-2 max-h-48 overflow-auto rounded-md border border-border">
          <table className="w-full text-left tabular-nums">
            <thead className="sticky top-0 bg-surface-2 text-foreground">
              <tr>
                <th scope="col" className="px-2 py-1 font-medium">{t("LoraTraining.step")}</th>
                {SERIES.map((series) => <th key={series.name} scope="col" className="px-2 py-1 font-medium">{t(series.label)}</th>)}
              </tr>
            </thead>
            <tbody>
              {losses.map((loss) => (
                <tr key={loss.step} className="border-t border-border">
                  <td className="px-2 py-1">{loss.step}</td>
                  <td className="px-2 py-1">{shown(loss.train)}</td>
                  <td className="px-2 py-1">{shown(loss.validation)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </details>
    </figure>
  );
}
