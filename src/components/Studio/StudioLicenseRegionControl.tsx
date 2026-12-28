import { useEffect, useState } from "react";
import { studioClient } from "../../lib/studioClient";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";

type Region = "eu" | "uk" | "us" | "kr" | "other";
const choices: { value: Region; labelKey: string }[] = [
  { value: "eu", labelKey: "StudioLicenseRegionControl.europeanUnion" },
  { value: "uk", labelKey: "StudioLicenseRegionControl.unitedKingdom" },
  { value: "us", labelKey: "StudioLicenseRegionControl.unitedStates" },
  { value: "kr", labelKey: "StudioLicenseRegionControl.southKorea" },
  { value: "other", labelKey: "StudioLicenseRegionControl.outsideAllFourExcludedTerritories" },
];

/** Jurisdiction must be consciously declared; no IP, timezone or UI language
 * is silently translated into a legal conclusion. This is not a license grant.
 * Only the backend decides whether a local model may download or execute. */
export function StudioLicenseRegionControl({ onChanged }: { onChanged?: () => void }) {
  const { t } = useT();
  const [region, setRegion] = useState<Region | "">("");
  const [acknowledged, setAcknowledged] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState<Region | null>(null);
  const [grantJson, setGrantJson] = useState("");
  const [grantResult, setGrantResult] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    studioClient.licenseRegion().then((current) => {
      if (!active) return;
      setSaved(current);
      setRegion(current ?? "");
    }).catch((reason) => {
      if (active) setError(String(reason));
    });
    return () => { active = false; };
  }, []);

  async function save() {
    if (!region || !acknowledged) return;
    setBusy(true);
    setError(null);
    try {
      await studioClient.setLicenseRegion(region);
      setSaved(region);
      setAcknowledged(false);
      onChanged?.();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  }

  async function importGrant() {
    if (!grantJson.trim()) return;
    setBusy(true);
    setGrantResult(null);
    setError(null);
    try {
      await studioClient.importMinimaxEntitlement(grantJson.trim());
      setGrantJson("");
      setGrantResult(t("StudioLicenseRegionControl.signedEntitlementVerifiedDeclaredTerrito"));
      onChanged?.();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  }

  async function clearGrant() {
    setBusy(true);
    setError(null);
    try {
      await studioClient.clearMinimaxEntitlement();
      setGrantResult(t("StudioLicenseRegionControl.savedEntitlementRevokedProfile"));
      onChanged?.();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="grid gap-2 rounded-md border border-border bg-background/60 p-3 text-xs">
      <div className="font-semibold text-foreground">{t("StudioLicenseRegionControl.localModelLicenseJurisdiction")}</div>
      <p className="text-muted">
        {t("StudioLicenseRegionControl.chooseWhereWillUseLocal")}
      </p>
      <label className="grid gap-1">
        <span className="text-muted">{t("StudioLicenseRegionControl.territoryUse")}</span>
        <select
          aria-label={t("StudioLicenseRegionControl.localModelTerritoryUse")}
          className="rounded border border-border bg-surface px-2 py-1 text-foreground"
          value={region}
          onChange={(event) => {
            setRegion(event.target.value as Region | "");
            setAcknowledged(false);
          }}
          disabled={busy}
        >
          <option value="">{t("StudioLicenseRegionControl.notDeclared")}</option>
          {choices.map((choice) => <option key={choice.value} value={choice.value}>{t(choice.labelKey)}</option>)}
        </select>
      </label>
      <label className="flex items-start gap-2 text-muted">
        <input type="checkbox" checked={acknowledged}
          onChange={(event) => setAcknowledged(event.target.checked)} disabled={busy || !region} />
        <span>{t("StudioLicenseRegionControl.iConfirmReflectsTerritoryWhere")}</span>
      </label>
      <div className="flex flex-wrap items-center gap-2">
        <button className="rounded border border-border px-2 py-1 text-foreground disabled:opacity-50"
          type="button" disabled={!region || !acknowledged || busy}
          onClick={() => void save()}>
          {busy ? t("StudioLicenseRegionControl.saving") : t("StudioLicenseRegionControl.saveModelJurisdiction")}
        </button>
        {saved && <span className="text-muted">{t("StudioLicenseRegionControl.saved", { label: t(choices.find((item) => item.value === saved)?.labelKey ?? "") })}</span>}
      </div>
      <p className="text-muted">
        {t("StudioLicenseRegionControl.minimaxH3DeploymentInsideExcluded")}<a className="underline" target="_blank" rel="noreferrer"
          href="https://huggingface.co/OpenVDN/vdn-minimax-h3-edge/blob/main/LICENSE">
          {t("StudioLicenseRegionControl.readOriginalLicense")}
        </a>.
      </p>
      <details className="rounded border border-border p-2">
        <summary className="cursor-pointer font-medium text-foreground">
          {t("StudioLicenseRegionControl.verifiedEnterpriseMinimaxH3License")}
        </summary>
        <p className="mt-2 text-muted">
          {t("StudioLicenseRegionControl.onlyOrganizationsHoldingSeparateWritten")}
        </p>
        <textarea rows={3} aria-label={t("StudioLicenseRegionControl.signedMinimaxEntitlementJson")}
          className="mt-2 w-full rounded border border-border bg-surface px-2 py-1 font-mono text-xs text-foreground"
          placeholder={t("StudioLicenseRegionControl.payloadbase64Signaturebase64")}
          value={grantJson} onChange={(event) => setGrantJson(event.target.value)}
          disabled={busy} />
        <div className="mt-2 flex flex-wrap gap-2">
          <button type="button" disabled={busy || !saved || !grantJson.trim()}
            className="rounded border border-border px-2 py-1 text-foreground disabled:opacity-50"
            onClick={() => void importGrant()}>
            {t("StudioLicenseRegionControl.verifyImportSignedEntitlement")}
          </button>
          <button type="button" disabled={busy}
            className="rounded border border-border px-2 py-1 text-foreground disabled:opacity-50"
            onClick={() => void clearGrant()}>
            {t("StudioLicenseRegionControl.revokeImportedEntitlement")}
          </button>
        </div>
        {grantResult && <p role="status" className="mt-2 text-muted">{grantResult}</p>}
      </details>
      {error && <p role="alert" className="text-danger">{shownError(error)}</p>}
    </div>
  );
}
