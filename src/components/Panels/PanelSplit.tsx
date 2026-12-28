import { ArrowUp, X } from "lucide-react";
import type { CSSProperties, KeyboardEvent, PointerEvent, ReactNode } from "react";
import { useT } from "../../lib/i18n";
import type { PanelSide } from "../../lib/panelLayout";
import { IconButton } from "../ui";

const MIN_SHARE = 0.2;
const clampShare = (share: number) => Math.min(1 - MIN_SHARE, Math.max(MIN_SHARE, share));

/** The part of the sidebar each of the two panels takes; `share` is the first one's. */
export function firstPanelStyle(side: PanelSide, share: number): CSSProperties {
  const rest = `${(1 - share) * 100}%`;
  return side === "below" ? { bottom: rest } : { right: rest };
}
export function secondPanelStyle(side: PanelSide, share: number): CSSProperties {
  const from = `${share * 100}%`;
  return side === "below" ? { top: from } : { left: from };
}

/** The line between two panels, moved with the pointer or the arrow keys. */
export function PanelDivider({ side, share, onShare }: { side: PanelSide; share: number; onShare: (share: number) => void }) {
  const { t } = useT();
  const below = side === "below";
  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    event.preventDefault();
    const line = event.currentTarget;
    const box = line.parentElement!.getBoundingClientRect();
    line.setPointerCapture(event.pointerId);
    const move = (moved: globalThis.PointerEvent) =>
      onShare(clampShare(below ? (moved.clientY - box.top) / box.height : (moved.clientX - box.left) / box.width));
    const end = () => {
      line.removeEventListener("pointermove", move);
      line.removeEventListener("pointerup", end);
      line.removeEventListener("pointercancel", end);
    };
    line.addEventListener("pointermove", move);
    line.addEventListener("pointerup", end);
    line.addEventListener("pointercancel", end);
  };
  const onKeyDown = (event: KeyboardEvent) => {
    const step = { [below ? "ArrowUp" : "ArrowLeft"]: -0.05, [below ? "ArrowDown" : "ArrowRight"]: 0.05 }[event.key];
    if (step === undefined) return;
    event.preventDefault();
    onShare(clampShare(share + step));
  };
  return (
    <div
      role="separator"
      tabIndex={0}
      aria-label={t("PanelLayout.divider")}
      aria-orientation={below ? "horizontal" : "vertical"}
      aria-valuenow={Math.round(share * 100)}
      onPointerDown={onPointerDown}
      onKeyDown={onKeyDown}
      style={secondPanelStyle(side, share)}
      className={`absolute z-20 bg-transparent transition-colors hover:bg-accent/40 focus-visible:bg-accent/60 focus-visible:outline-none active:bg-accent/60 ${
        below ? "inset-x-0 h-1.5 -translate-y-1/2 cursor-ns-resize" : "inset-y-0 w-1.5 -translate-x-1/2 cursor-ew-resize"
      }`}
    />
  );
}

/** The second panel's heading, in place of a tab. */
export function SecondPanelHeading({ icon, title, onPointerDown, onContextMenu, onBack, onClose }: {
  icon: ReactNode;
  title: string;
  onPointerDown: (event: PointerEvent) => void;
  onContextMenu: (event: React.MouseEvent) => void;
  onBack: () => void;
  onClose: () => void;
}) {
  const { t } = useT();
  return (
    <div className="flex h-9 shrink-0 items-center gap-1 border-b border-border pl-3 pr-2" onContextMenu={onContextMenu}>
      <div className="flex min-w-0 flex-1 cursor-grab touch-none items-center gap-1.5 text-sm text-foreground" onPointerDown={onPointerDown}>
        {icon}
        <span className="truncate">{title}</span>
      </div>
      <IconButton size="sm" onClick={onBack} aria-label={t("PanelLayout.back")} title={t("PanelLayout.back")}>
        <ArrowUp size={14} />
      </IconButton>
      <IconButton size="sm" onClick={onClose} aria-label={t("App.closeRightTab")} title={t("App.closeRightTab")}>
        <X size={14} />
      </IconButton>
    </div>
  );
}
