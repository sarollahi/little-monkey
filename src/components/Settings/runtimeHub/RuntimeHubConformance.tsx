import { useState } from "react";
import { BadgeCheck, ShieldAlert } from "lucide-react";
import { StatusPill, type PillTone } from "../../ui";
import type {
  ConformanceCheckStatus,
  ConformanceSectionId,
  ConformanceSectionStatus,
} from "../../../lib/runtimeHubClient";
import { useRuntimeHubStore } from "../../../store/runtimeHubStore";
import { BusyButton, CONTROL_CLASS, ErrorNotice, Field, SectionHeading } from "./RuntimeHubShared";
import { useT } from "../../../lib/i18n";
import "../../../lib/i18n/settingsTexts";
import { wordFor } from "../../../lib/i18n/words";

/** Mirrors `http_policy::DEFAULT_HTTP_PORT`. */
const DEFAULT_TARGET = "http://127.0.0.1:1234";

const SECTIONS: { id: ConformanceSectionId; labelKey: string; covers: string }[] = [
  { id: "contract", labelKey: "RuntimeHubConformance.contract", covers: "K19" },
  { id: "isolation", labelKey: "RuntimeHubConformance.isolation", covers: "K3" },
  { id: "limits", labelKey: "RuntimeHubConformance.limits", covers: "K4/K5" },
  { id: "ledger", labelKey: "RuntimeHubConformance.ledger", covers: "K12" },
];

const SECTION_TONE: Record<ConformanceSectionStatus, PillTone> = {
  passed: "success",
  failed: "danger",
  incomplete: "warning",
  skipped: "neutral",
};

const SECTION_LABEL_KEYS: Record<ConformanceSectionStatus, string> = {
  passed: "RuntimeHubConformance.pass",
  failed: "RuntimeHubConformance.fail",
  incomplete: "RuntimeHubConformance.incomplete",
  skipped: "RuntimeHubConformance.skipped",
};

const CHECK_TONE: Record<ConformanceCheckStatus, PillTone> = {
  passed: "success",
  failed: "danger",
  skipped: "neutral",
};

export function RuntimeHubConformance() {
  const { t } = useT();
  const report = useRuntimeHubStore((state) => state.conformanceReport);
  const run = useRuntimeHubStore((state) => state.runConformanceSuite);
  const busy = useRuntimeHubStore((state) => state.busy["conformance-suite"]);
  const error = useRuntimeHubStore((state) => state.errors["conformance-suite"]);

  const [baseUrl, setBaseUrl] = useState(DEFAULT_TARGET);
  const [token, setToken] = useState("");
  const [selected, setSelected] = useState<ConformanceSectionId[]>([]);

  const toggle = (id: ConformanceSectionId) =>
    setSelected((current) =>
      current.includes(id) ? current.filter((entry) => entry !== id) : [...current, id],
    );

  return (
    <section className="flex flex-col gap-4 rounded-lg border border-border bg-background p-4">
      <SectionHeading
        title={t("RuntimeHubConformance.conformanceSuiteK21")}
        description={t("RuntimeHubConformance.publishedRunnableSuiteSameOne")}
      />

      <div className="grid gap-4 sm:grid-cols-2">
        <Field label={t("RuntimeHubConformance.nodeBaseUrl")} hint={t("RuntimeHubConformance.anyLiveListenerIncludingOne")}>
          <input
            value={baseUrl}
            onChange={(event) => setBaseUrl(event.target.value)}
            className={`${CONTROL_CLASS} font-mono`}
            placeholder={DEFAULT_TARGET}
          />
        </Field>
        <Field label={t("RuntimeHubConformance.apiToken")} hint={t("RuntimeHubConformance.neverStoredMintOneSettings")}>
          <input
            type="password"
            value={token}
            onChange={(event) => setToken(event.target.value)}
            className={`${CONTROL_CLASS} font-mono`}
            placeholder={t("RuntimeHubConformance.leaveEmptyIfNodeNeeds")}
          />
        </Field>
      </div>

      <fieldset className="flex flex-wrap items-center gap-3">
        <legend className="sr-only">{t("RuntimeHubConformance.sectionsRun")}</legend>
        <span className="text-xs text-muted">{t("RuntimeHubConformance.sectionsNoneSelectedRunsAll")}</span>
        {SECTIONS.map((section) => (
          <label key={section.id} className="flex items-center gap-1.5 text-xs text-foreground">
            <input
              type="checkbox"
              checked={selected.includes(section.id)}
              onChange={() => toggle(section.id)}
              className="size-4"
            />
            {t(section.labelKey)} <span className="text-faint">({section.covers})</span>
          </label>
        ))}
      </fieldset>

      <ErrorNotice message={error} />

      <div className="flex justify-end">
        <BusyButton
          type="button"
          busy={busy}
          disabled={!baseUrl.trim()}
          onClick={() => void run(baseUrl.trim(), token.trim() || null, selected)}
        >
          <BadgeCheck size={15} aria-hidden="true" /> {t("RuntimeHubConformance.runConformanceSuite")}
        </BusyButton>
      </div>

      {report && (
        <div className="flex flex-col gap-3">
          <div className="flex flex-wrap items-center gap-2 text-xs text-muted">
            {report.verdict.state === "compatible" ? (
              <StatusPill tone="success">{t("RuntimeHubConformance.compatible", { suiteRevision: report.verdict.suiteRevision })}</StatusPill>
            ) : (
              <StatusPill tone="danger">{t("RuntimeHubConformance.notCompatible")}</StatusPill>
            )}
            <span className="font-mono">{report.target}</span>
            {report.nodeSuiteRevision && report.nodeSuiteRevision !== report.suiteRevision && (
              <span className="flex items-center gap-1">
                <ShieldAlert size={13} aria-hidden="true" />
                {t("RuntimeHubConformance.nodeBuiltAgainst", { nodeSuiteRevision: report.nodeSuiteRevision })}
              </span>
            )}
          </div>

          {report.verdict.state === "notCompatible" && (
            <ul className="list-disc pl-5 text-xs text-danger">
              {report.verdict.reasons.map((reason) => (
                <li key={reason}>{reason}</li>
              ))}
            </ul>
          )}

          {report.skippedOptionalSections.length > 0 && (
            <p className="text-xs text-muted">
              {t("RuntimeHubConformance.optionalSectionsNotRun", { skippedOptionalSections: report.skippedOptionalSections.join(", ") })}
            </p>
          )}

          {report.sections.map((section) => (
            <section key={section.id} className="rounded-md border border-border p-3">
              <h4 className="mb-2 flex flex-wrap items-center gap-2 text-sm font-semibold text-foreground">
                {section.id}
                <span className="text-xs font-normal text-muted">
                  {wordFor(section.requirement)} · {section.covers}
                </span>
                <StatusPill tone={SECTION_TONE[section.status]}>
                  {t(SECTION_LABEL_KEYS[section.status])}
                </StatusPill>
              </h4>
              {section.skipReason && <p className="text-xs text-muted">{section.skipReason}</p>}
              {section.checks.length > 0 && (
                <ul className="flex flex-col gap-1.5">
                  {section.checks.map((check) => (
                    <li key={check.id} className="flex flex-wrap items-baseline gap-2 text-xs">
                      <StatusPill tone={CHECK_TONE[check.status]}>{wordFor(check.status)}</StatusPill>
                      <span className="font-mono text-foreground">{check.id}</span>
                      <span className="text-muted">{check.detail}</span>
                    </li>
                  ))}
                </ul>
              )}
            </section>
          ))}
        </div>
      )}
    </section>
  );
}

export default RuntimeHubConformance;
