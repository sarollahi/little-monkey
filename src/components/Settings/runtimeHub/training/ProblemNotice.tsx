import type { ReactNode } from "react";
import { AlertCircle, TriangleAlert } from "lucide-react";

import { problemText, type Problem } from "../../../../lib/loraTraining";
import { useT } from "../../../../lib/i18n";
import "../../../../lib/i18n/settingsTexts";

const TONES = {
  danger: "border-danger/30 bg-danger-soft text-danger",
  warning: "border-warning/30 bg-warning-soft text-warning",
  neutral: "border-border bg-surface-2 text-foreground",
};

export function ProblemNotice({
  problem,
  tone = "danger",
  children,
}: {
  problem: Problem | null | undefined;
  tone?: keyof typeof TONES;
  children?: ReactNode;
}) {
  const { t } = useT();
  if (!problem) return null;
  const Icon = tone === "danger" ? AlertCircle : TriangleAlert;
  return (
    <div role={tone === "danger" ? "alert" : "status"} className={`flex items-start gap-2 rounded-lg border px-3 py-2.5 text-sm ${TONES[tone]}`}>
      <Icon size={16} className="mt-0.5 shrink-0" aria-hidden="true" />
      <div className="min-w-0 flex-1 space-y-1">
        <p className="break-words">{problemText(t, problem)}</p>
        {problem.detail && (
          <details className="text-xs">
            <summary className="cursor-pointer">{t("LoraTraining.technicalDetails")}</summary>
            <p className="mt-1 whitespace-pre-wrap break-words font-mono">{problem.detail}</p>
          </details>
        )}
        {children}
      </div>
    </div>
  );
}
