import { useEffect, useRef } from "react";
import { AppWindow, ArrowLeft, ArrowRight, ArrowUp, Columns2, Rows2, type LucideIcon } from "lucide-react";
import { useT } from "../../lib/i18n";
import { movePanel, placePanel, stripTabs, type PanelLayout } from "../../lib/panelLayout";

/** Everything dragging a tab can do, and opening its panel in a window of its own. */
export function PanelMenu<K extends string>({ kind, layout, onLayout, onNewWindow, onClose }: {
  kind: K;
  layout: PanelLayout<K>;
  onLayout: (layout: PanelLayout<K>) => void;
  /** Absent for a panel that cannot leave its window. */
  onNewWindow?: () => void;
  onClose: () => void;
}) {
  const { t } = useT();
  const menu = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    menu.current?.querySelector<HTMLElement>("button:not(:disabled)")?.focus();
    return () => before?.focus?.();
  }, []);

  const second = layout.second?.kind === kind;
  const strip = stripTabs(layout);
  const at = strip.indexOf(kind);
  const items: Array<{ icon: LucideIcon; name: string; run: () => void; disabled?: boolean }> = [
    ...(second
      ? [{ icon: ArrowUp, name: t("PanelLayout.back"), run: () => onLayout(movePanel(layout, kind, null)) }]
      : [
          { icon: ArrowLeft, name: t("PanelLayout.left"), disabled: at <= 0, run: () => onLayout(movePanel(layout, kind, strip[at - 1])) },
          {
            icon: ArrowRight,
            name: t("PanelLayout.right"),
            disabled: at < 0 || at === strip.length - 1,
            run: () => onLayout(movePanel(layout, kind, strip[at + 2] ?? null)),
          },
        ]),
    ...(["below", "beside"] as const).map((side) => ({
      icon: side === "below" ? Rows2 : Columns2,
      name: t(`PanelLayout.${side}`),
      disabled: layout.tabs.length < 2 || (second && layout.second?.side === side),
      run: () => onLayout(placePanel(layout, kind, side)),
    })),
    ...(onNewWindow ? [{ icon: AppWindow, name: t("PanelLayout.newWindow"), run: onNewWindow }] : []),
  ];

  const onKeyDown = (event: React.KeyboardEvent) => {
    if (event.key === "Escape") {
      event.stopPropagation();
      onClose();
      return;
    }
    const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    if (step === 0) return;
    event.preventDefault();
    const buttons = [...menu.current!.querySelectorAll<HTMLElement>("button:not(:disabled)")];
    const next = buttons.indexOf(document.activeElement as HTMLElement) + step;
    buttons[(next + buttons.length) % buttons.length]?.focus();
  };

  return (
    <>
      <div className="fixed inset-0 z-30" onClick={onClose} onContextMenu={(event) => { event.preventDefault(); onClose(); }} />
      <div
        ref={menu}
        role="menu"
        aria-label={t("PanelLayout.menu")}
        onKeyDown={onKeyDown}
        className="absolute left-3 top-full z-40 mt-1 w-64 rounded-xl border border-border bg-background p-1.5 shadow-xl"
      >
        {items.map(({ icon: Icon, name, run, disabled }) => (
          <button
            key={name}
            type="button"
            role="menuitem"
            disabled={disabled}
            onClick={() => {
              onClose();
              run();
            }}
            className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-sm text-foreground hover:bg-surface-2 focus-visible:bg-surface-2 focus-visible:outline-none disabled:opacity-50"
          >
            <Icon size={15} className="shrink-0 text-faint" />
            <span className="min-w-0 flex-1 truncate">{name}</span>
          </button>
        ))}
      </div>
    </>
  );
}
