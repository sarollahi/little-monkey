import { useEffect, useState } from "react";
import { Copy, Link2, Save, Shield, ShieldOff, Trash2 } from "lucide-react";
import { Button, StatusPill, Phrase } from "../../ui";
import type {
  ApiBackend,
  ApiScope,
  LanServerPolicy,
  PairingRequest,
  TlsPolicy,
} from "../../../lib/runtimeHubClient";
import { useRuntimeHubStore } from "../../../store/runtimeHubStore";
import {
  BusyButton,
  CONTROL_CLASS,
  ErrorNotice,
  Field,
  formatDate,
  labelize,
  SectionHeading,
  SuccessNotice,
  Toggle,
} from "./RuntimeHubShared";
import { useT, shownError } from "../../../lib/i18n";
import "../../../lib/i18n/settingsTexts";
import { wordFor } from "../../../lib/i18n/words";

const BACKENDS: ApiBackend[] = ["managed_local", "ollama", "mlx", "cloud_provider"];
const SCOPES: ApiScope[] = [
  "chat_completions",
  "responses",
  "messages",
  "model_discover",
  "model_download",
  "model_load",
  "model_unload",
  "model_delete",
  "model_status",
];
const MUTATION_SCOPES: ApiScope[] = ["model_download", "model_load", "model_unload", "model_delete"];

function defaultPolicy(): LanServerPolicy {
  return {
    bindAddress: "127.0.0.1",
    port: 1234,
    requireAuthentication: true,
    pairingRequired: true,
    tls: { mode: "disabled" },
    corsAllowlist: [],
    allowedBackends: ["managed_local", "ollama", "mlx"],
    allowedLanMutations: [],
    allowCloudProvidersOverLan: false,
    rateLimit: { windowMs: 60_000, maxRequests: 60, maxInputBytes: 64 * 1024 * 1024 },
    pairingTtlMs: 5 * 60_000,
  };
}

function toggleItem<T extends string>(values: T[], value: T): T[] {
  return values.includes(value) ? values.filter((entry) => entry !== value) : [...values, value];
}

function CheckboxGrid<T extends string>({
  label,
  values,
  options,
  onChange,
  disabled,
}: {
  label: string;
  values: T[];
  options: T[];
  onChange: (values: T[]) => void;
  disabled?: (value: T) => boolean;
}) {
  return (
    <fieldset>
      <legend className="mb-1.5 text-sm font-medium text-foreground">{label}</legend>
      <div className="grid gap-2 sm:grid-cols-2">
        {options.map((option) => (
          <label key={option} className="flex min-h-11 cursor-pointer items-center gap-2 rounded-md border border-border bg-surface-2 px-3 py-2 text-sm text-foreground has-[:disabled]:cursor-not-allowed has-[:disabled]:opacity-50">
            <input
              type="checkbox"
              checked={values.includes(option)}
              disabled={disabled?.(option)}
              onChange={() => onChange(toggleItem(values, option))}
              className="h-4 w-4 rounded border-border accent-[var(--color-accent)] focus-visible:ring-2 focus-visible:ring-accent"
            />
            {labelize(option)}
          </label>
        ))}
      </div>
    </fieldset>
  );
}

function PolicyEditor() {
  const { t } = useT();
  const savedPolicy = useRuntimeHubStore((state) => state.lanPolicy);
  const configure = useRuntimeHubStore((state) => state.configureLan);
  const validate = useRuntimeHubStore((state) => state.validateLanPolicy);
  const disable = useRuntimeHubStore((state) => state.disableLan);
  const serverStatus = useRuntimeHubStore((state) => state.httpServerStatus);
  const startServer = useRuntimeHubStore((state) => state.startHttpServer);
  const stopServer = useRuntimeHubStore((state) => state.stopHttpServer);
  const storeTlsIdentity = useRuntimeHubStore((state) => state.storeTlsIdentity);
  const busy = useRuntimeHubStore((state) => state.busy);
  const error = useRuntimeHubStore((state) => state.errors["lan-policy"] ?? state.errors["lan-disable"] ?? state.errors["http-server"]);
  const tlsError = useRuntimeHubStore((state) => state.errors["tls-identity"]);
  const [policy, setPolicy] = useState<LanServerPolicy>(() => savedPolicy ?? defaultPolicy());
  const [validated, setValidated] = useState(false);
  const [disableConfirmation, setDisableConfirmation] = useState("");
  const [showDisable, setShowDisable] = useState(false);
  const [certificatePem, setCertificatePem] = useState("");
  const [privateKeyPem, setPrivateKeyPem] = useState("");
  const [identityStored, setIdentityStored] = useState(false);

  useEffect(() => {
    if (savedPolicy) setPolicy(savedPolicy);
  }, [savedPolicy]);

  const tls = policy.tls;
  const effectivePolicy = savedPolicy ?? policy;
  const effectiveTls = effectivePolicy.tls;
  const visibleEndpoint = serverStatus?.bindAddress && serverStatus.port
    ? `${serverStatus.tls ? "https" : "http"}://${serverStatus.bindAddress}:${serverStatus.port}`
    : `${effectiveTls.mode === "certificate" ? "https" : "http"}://${effectivePolicy.bindAddress}:${effectivePolicy.port}`;

  function patch(next: Partial<LanServerPolicy>) {
    setPolicy((current) => ({ ...current, ...next }));
    setValidated(false);
  }

  function setTlsMode(mode: "disabled" | "certificate") {
    const next: TlsPolicy = mode === "disabled"
      ? { mode: "disabled" }
      : { mode: "certificate", certificate_sha256: "", private_key_reference: "", minimum_version: "1.3" };
    patch({ tls: next });
  }

  function installIdentity() {
    if (tls.mode !== "certificate") return;
    setIdentityStored(false);
    void storeTlsIdentity(tls.private_key_reference, certificatePem, privateKeyPem)
      .then((fingerprint) => {
        patch({ tls: { ...tls, certificate_sha256: fingerprint } });
        setPrivateKeyPem("");
        setIdentityStored(true);
      })
      .catch(() => {});
  }

  return (
    <section className="rounded-lg border border-border bg-background p-4" aria-labelledby="lan-policy-heading">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <div className="flex flex-wrap items-center gap-2">
            <h3 id="lan-policy-heading" className="text-sm font-semibold text-foreground">{t("RuntimeHubLan.serverPolicy")}</h3>
            <StatusPill tone={serverStatus?.status === "running" ? "success" : serverStatus?.status === "error" ? "danger" : savedPolicy ? "warning" : "neutral"}>
              {serverStatus?.status === "running" ? t("RuntimeHubLan.listening") : serverStatus?.status === "error" ? t("RuntimeHubLan.listenerError") : savedPolicy ? t("RuntimeHubLan.configuredStopped") : t("RuntimeHubLan.disabled")}
            </StatusPill>
          </div>
          <p className="mt-1 text-xs leading-5 text-muted">{t("RuntimeHubLan.nonLoopbackInterfacesRequireTls")}</p>
        </div>
      </div>

      <div className="mt-4 grid gap-4 sm:grid-cols-2">
        <Field label={t("RuntimeHubLan.bindAddress")} hint={t("RuntimeHubLan.exactInterfaceIpOnlyWildcard")}>
          <input value={policy.bindAddress} onChange={(event) => patch({ bindAddress: event.target.value })} className={`${CONTROL_CLASS} font-mono`} />
        </Field>
        <Field label={t("RuntimeHubLan.port")}>
          <input type="number" min={1} max={65535} value={policy.port} onChange={(event) => patch({ port: Number(event.target.value) })} className={CONTROL_CLASS} />
        </Field>
        <Field label={t("RuntimeHubLan.pairingLifetimeSeconds")} hint={t("RuntimeHubLan.n30Seconds1Hour")}>
          <input type="number" min={30} max={3600} value={policy.pairingTtlMs / 1000} onChange={(event) => patch({ pairingTtlMs: Number(event.target.value) * 1000 })} className={CONTROL_CLASS} />
        </Field>
        <Field label={t("RuntimeHubLan.corsOrigins")} hint={t("RuntimeHubLan.oneExactHttpSOrigin")}>
          <textarea
            value={policy.corsAllowlist.join("\n")}
            onChange={(event) => patch({ corsAllowlist: event.target.value.split("\n").map((line) => line.trim()).filter(Boolean) })}
            rows={3}
            className={`${CONTROL_CLASS} resize-y font-mono`}
            placeholder="https://trusted-device.example"
          />
        </Field>
      </div>

      <div className="mt-4 grid gap-3 sm:grid-cols-2">
        <Toggle checked={policy.requireAuthentication} onChange={(requireAuthentication) => patch({ requireAuthentication })} label={t("RuntimeHubLan.requireBearerAuthentication")} />
        <Toggle checked={policy.pairingRequired} onChange={(pairingRequired) => patch({ pairingRequired })} label={t("RuntimeHubLan.requirePairing")} />
        <Toggle
          checked={policy.allowCloudProvidersOverLan}
          onChange={(allowCloudProvidersOverLan) => patch({ allowCloudProvidersOverLan })}
          label={t("RuntimeHubLan.allowCloudProvidersOverLan")}
          description={t("RuntimeHubLan.onlyValidLoopbackPolicyNon")}
        />
      </div>

      <div className="mt-4">
        <Field label={t("RuntimeHubLan.tlsPolicy")}>
          <select value={tls.mode} onChange={(event) => setTlsMode(event.target.value as "disabled" | "certificate")} className={CONTROL_CLASS}>
            <option value="disabled">{t("RuntimeHubLan.disabledLoopbackOnly")}</option>
            <option value="certificate">{t("RuntimeHubLan.certificateReference")}</option>
          </select>
        </Field>
        {tls.mode === "certificate" && (
          <div className="mt-3 grid gap-4 sm:grid-cols-2">
            <Field label={t("RuntimeHubLan.certificateSha256")} hint={t("RuntimeHubLan.calculatedLeafCertificateWhenStore")}>
              <input value={tls.certificate_sha256} onChange={(event) => patch({ tls: { ...tls, certificate_sha256: event.target.value } })} className={`${CONTROL_CLASS} font-mono`} />
            </Field>
            <Field label={t("RuntimeHubLan.privateKeyReference")} hint={t("RuntimeHubLan.secureKeychainReferenceIdNever")}>
              <input value={tls.private_key_reference} onChange={(event) => patch({ tls: { ...tls, private_key_reference: event.target.value } })} className={`${CONTROL_CLASS} font-mono`} />
            </Field>
            <Field label={t("RuntimeHubLan.minimumTlsVersion")}>
              <select value={tls.minimum_version} onChange={(event) => patch({ tls: { ...tls, minimum_version: event.target.value as "1.2" | "1.3" } })} className={CONTROL_CLASS}>
                <option value="1.3">{t("RuntimeHubLan.tls13")}</option>
                <option value="1.2">{t("RuntimeHubLan.tls12")}</option>
              </select>
            </Field>
            <div className="sm:col-span-2 rounded-md border border-border bg-surface-2 p-3">
              <p className="text-sm font-medium text-foreground">{t("RuntimeHubLan.installTlsIdentityOsKeychain")}</p>
              <p className="mt-1 text-xs leading-5 text-muted">{t("RuntimeHubLan.privateKeyCrossesLocalTauri")}</p>
              <div className="mt-3 grid gap-3 lg:grid-cols-2">
                <Field label={t("RuntimeHubLan.certificatePem")}>
                  <textarea value={certificatePem} onChange={(event) => setCertificatePem(event.target.value)} rows={7} spellCheck={false} className={`${CONTROL_CLASS} resize-y font-mono text-xs`} placeholder={t("RuntimeHubLan.beginCertificate")} />
                </Field>
                <Field label={t("RuntimeHubLan.privateKeyPem")}>
                  <textarea value={privateKeyPem} onChange={(event) => setPrivateKeyPem(event.target.value)} rows={7} spellCheck={false} className={`${CONTROL_CLASS} resize-y font-mono text-xs`} placeholder={t("RuntimeHubLan.beginPrivateKey")} autoComplete="off" />
                </Field>
              </div>
              <ErrorNotice message={tlsError} />
              {identityStored && <div className="mt-3"><SuccessNotice>{t("RuntimeHubLan.identityValidatedStoredCertificateFinger")}</SuccessNotice></div>}
              <div className="mt-3 flex justify-end">
                <BusyButton type="button" busy={busy["tls-identity"]} disabled={!tls.private_key_reference || !certificatePem || !privateKeyPem} onClick={installIdentity}>
                  <Shield size={15} aria-hidden="true" /> {t("RuntimeHubLan.storeIdentitySecurely")}
                </BusyButton>
              </div>
            </div>
          </div>
        )}
      </div>

      <div className="mt-4 grid gap-4 lg:grid-cols-2">
        <CheckboxGrid
          label={t("RuntimeHubLan.allowedBackends")}
          values={policy.allowedBackends}
          options={BACKENDS}
          onChange={(allowedBackends) => patch({ allowedBackends })}
        />
        <CheckboxGrid
          label={t("RuntimeHubLan.allowedLanMutations")}
          values={policy.allowedLanMutations}
          options={MUTATION_SCOPES}
          onChange={(allowedLanMutations) => patch({ allowedLanMutations })}
        />
      </div>

      <div className="mt-4 grid gap-4 sm:grid-cols-3">
        <Field label={t("RuntimeHubLan.rateWindowSeconds")}>
          <input type="number" min={1} value={policy.rateLimit.windowMs / 1000} onChange={(event) => patch({ rateLimit: { ...policy.rateLimit, windowMs: Number(event.target.value) * 1000 } })} className={CONTROL_CLASS} />
        </Field>
        <Field label={t("RuntimeHubLan.requestsPerWindow")}>
          <input type="number" min={1} value={policy.rateLimit.maxRequests} onChange={(event) => patch({ rateLimit: { ...policy.rateLimit, maxRequests: Number(event.target.value) } })} className={CONTROL_CLASS} />
        </Field>
        <Field label={t("RuntimeHubLan.inputBytesPerWindow")}>
          <input type="number" min={1} value={policy.rateLimit.maxInputBytes} onChange={(event) => patch({ rateLimit: { ...policy.rateLimit, maxInputBytes: Number(event.target.value) } })} className={CONTROL_CLASS} />
        </Field>
      </div>

      <ErrorNotice message={error} />
      {validated && <div className="mt-3"><SuccessNotice>{t("RuntimeHubLan.policyPassedStrictServerSide")}</SuccessNotice></div>}
      {serverStatus && (
        <div className="mt-3 rounded-md border border-border bg-surface-2 p-3 text-xs text-muted">
          <p className="font-medium text-foreground">
            {serverStatus.status === "running"
              ? visibleEndpoint
              : t("RuntimeHubLan.listener", { status: serverStatus.status })}
          </p>
          <p className="mt-1">{t("RuntimeHubLan.completed", { requestCount: serverStatus.requestCount })} · {t("RuntimeHubLan.active", { activeRequests: serverStatus.activeRequests })} · {t("RuntimeHubLan.lastRequest", { lastRequestAtMs: formatDate(serverStatus.lastRequestAtMs) })}</p>
          {serverStatus.lastError && <p className="mt-1 text-danger">{shownError(serverStatus.lastError)}</p>}
        </div>
      )}

      <div className="mt-3 rounded-md border border-border bg-surface-2 p-3" aria-label={t("RuntimeHubLan.effectiveLanApiSecurity")}>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <p className="text-sm font-medium text-foreground">{savedPolicy ? t("RuntimeHubLan.effectiveListenerSecurity") : t("RuntimeHubLan.draftListenerSecurity")}</p>
          <code className="break-all rounded bg-background px-2 py-1 font-mono text-xs text-foreground">{visibleEndpoint}</code>
        </div>
        <dl className="mt-3 grid gap-3 text-xs sm:grid-cols-2 lg:grid-cols-4">
          <div>
            <dt className="font-medium text-foreground">{t("RuntimeHubLan.authentication")}</dt>
            <dd className="mt-1 text-muted">{effectivePolicy.requireAuthentication ? t("RuntimeHubLan.scopedBearerTokenRequired") : t("RuntimeHubLan.internalLoopbackAccess")}{effectivePolicy.pairingRequired ? t("RuntimeHubLan.pairingRequired") : ""}</dd>
          </div>
          <div>
            <dt className="font-medium text-foreground">TLS</dt>
            <dd className="mt-1 break-words text-muted">{effectiveTls.mode === "certificate" ? t("RuntimeHubLan.tlsFingerprintPinned", { minimumVersion: effectiveTls.minimum_version }) : t("RuntimeHubLan.plainHttpLoopbackOnly")}</dd>
          </div>
          <div>
            <dt className="font-medium text-foreground">{t("RuntimeHubLan.browserOrigins")}</dt>
            <dd className="mt-1 break-words text-muted">{effectivePolicy.corsAllowlist.length ? effectivePolicy.corsAllowlist.join(", ") : t("RuntimeHubLan.noCrossOriginBrowserAccess")}</dd>
          </div>
          <div>
            <dt className="font-medium text-foreground">{t("RuntimeHubLan.apiBoundary")}</dt>
            <dd className="mt-1 text-muted">{t("RuntimeHubLan.inferenceScopedModelLifecycleOnly")} · {t("RuntimeHubLan.noFilesShellGitMcp")}</dd>
          </div>
        </dl>
        <p className="mt-3 break-words border-t border-border pt-3 text-xs text-muted">
          {t("RuntimeHubLan.backends")} {effectivePolicy.allowedBackends.map(labelize).join(", ") || t("RuntimeHubLan.none")} · {t("RuntimeHubLan.lanMutations")} {effectivePolicy.allowedLanMutations.map(labelize).join(", ") || t("RuntimeHubLan.none")} · {t("RuntimeHubLan.corsUsesExactOriginMatching")}
        </p>
      </div>

      <div className="mt-4 flex flex-wrap justify-end gap-2">
        {savedPolicy && serverStatus?.status === "running" && (
          <BusyButton type="button" busy={busy["http-server"]} onClick={() => void stopServer().catch(() => {})}>
            <ShieldOff size={15} aria-hidden="true" /> {t("RuntimeHubLan.stopListener")}
          </BusyButton>
        )}
        {savedPolicy && serverStatus?.status !== "running" && (
          <BusyButton type="button" busy={busy["http-server"]} onClick={() => void startServer().catch(() => {})}>
            <Shield size={15} aria-hidden="true" /> {t("RuntimeHubLan.startListener")}
          </BusyButton>
        )}
        {savedPolicy && (
          <Button type="button" variant="danger" className="min-h-11" onClick={() => setShowDisable(true)}>
            <ShieldOff size={15} aria-hidden="true" /> {t("RuntimeHubLan.disableLanApi")}
          </Button>
        )}
        <BusyButton
          type="button"
          busy={busy["lan-policy"]}
          onClick={() => void validate(policy).then(() => setValidated(true)).catch(() => setValidated(false))}
        >
          <Shield size={15} aria-hidden="true" /> {t("RuntimeHubLan.validate")}
        </BusyButton>
        <BusyButton type="button" variant="primary" busy={busy["lan-policy"]} onClick={() => void configure(policy).then(() => setValidated(true)).catch(() => setValidated(false))}>
          <Save size={15} aria-hidden="true" /> {t("RuntimeHubLan.saveStart")}
        </BusyButton>
      </div>

      {showDisable && (
        <div className="mt-4 rounded-md border border-danger/30 bg-danger-soft p-3">
          <p className="text-xs leading-5 text-danger"><Phrase text={t("RuntimeHubLan.disablingLanApiRevokesAll")} parts={{ words: <code className="font-mono font-semibold">DISABLE LAN API</code> }} /></p>
          <input value={disableConfirmation} onChange={(event) => setDisableConfirmation(event.target.value)} className={`${CONTROL_CLASS} mt-3 font-mono`} aria-label={t("RuntimeHubLan.disableLanApiConfirmation")} autoComplete="off" />
          <div className="mt-3 flex flex-wrap justify-end gap-2">
            <Button type="button" className="min-h-11" onClick={() => { setShowDisable(false); setDisableConfirmation(""); }}>{t("RuntimeHubLan.keepEnabled")}</Button>
            <BusyButton
              type="button"
              variant="danger"
              busy={busy["lan-disable"]}
              disabled={disableConfirmation !== "DISABLE LAN API"}
              onClick={() => void disable().then(() => { setShowDisable(false); setDisableConfirmation(""); }).catch(() => {})}
            >
              <ShieldOff size={15} aria-hidden="true" /> {t("RuntimeHubLan.disableRevokeTokens")}
            </BusyButton>
          </div>
        </div>
      )}
    </section>
  );
}

function PairingPanel() {
  const { t } = useT();
  const policy = useRuntimeHubStore((state) => state.lanPolicy);
  const challenge = useRuntimeHubStore((state) => state.pairingChallenge);
  const pairedToken = useRuntimeHubStore((state) => state.pairedToken);
  const beginPairing = useRuntimeHubStore((state) => state.beginPairing);
  const completePairing = useRuntimeHubStore((state) => state.completePairing);
  const dismissToken = useRuntimeHubStore((state) => state.dismissPairedToken);
  const busy = useRuntimeHubStore((state) => state.busy["lan-pairing"]);
  const error = useRuntimeHubStore((state) => state.errors["lan-pairing"]);
  const installedModels = useRuntimeHubStore((state) => state.installedModels);
  const [clientLabel, setClientLabel] = useState("");
  const [scopes, setScopes] = useState<ApiScope[]>(["chat_completions", "responses", "messages", "model_discover", "model_status"]);
  const [backends, setBackends] = useState<ApiBackend[]>(["managed_local", "ollama", "mlx"]);
  const [allowedModels, setAllowedModels] = useState<string[]>([]);
  const [expiresHours, setExpiresHours] = useState(24);
  const [pairingCode, setPairingCode] = useState("");
  const [remoteAddress, setRemoteAddress] = useState("127.0.0.1");
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (challenge) setPairingCode(challenge.pairingCode);
  }, [challenge]);

  function begin() {
    const request: PairingRequest = {
      clientLabel: clientLabel.trim(),
      scopes,
      backends,
      allowedModels,
      tokenExpiresAtMs: expiresHours > 0 ? Date.now() + expiresHours * 60 * 60_000 : null,
    };
    void beginPairing(request, remoteAddress).catch(() => {});
  }

  async function copyToken() {
    if (!pairedToken) return;
    try {
      await navigator.clipboard.writeText(pairedToken.token);
      setCopied(true);
      globalThis.setTimeout(() => setCopied(false), 1500);
    } catch {
      setCopied(false);
    }
  }

  return (
    <section className="rounded-lg border border-border bg-background p-4" aria-labelledby="lan-pairing-heading">
      <SectionHeading
        title={t("RuntimeHubLan.pairNewApiClientRecommended")}
        description={t("RuntimeHubLan.useFlowEveryNewIde")}
      />
      {!policy && <div className="mt-3"><ErrorNotice message={t("RuntimeHubLan.enableSaveLanPolicyBefore")} /></div>}
      <div className="mt-4 grid gap-4 sm:grid-cols-2">
        <Field label={t("RuntimeHubLan.clientLabel")}>
          <input value={clientLabel} onChange={(event) => setClientLabel(event.target.value)} className={CONTROL_CLASS} placeholder={t("RuntimeHubLan.vsCodeLaptop")} />
        </Field>
        <Field label={t("RuntimeHubLan.observedRemoteAddress")}>
          <input value={remoteAddress} onChange={(event) => setRemoteAddress(event.target.value)} className={`${CONTROL_CLASS} font-mono`} />
        </Field>
        <Field label={t("RuntimeHubLan.tokenLifetimeHours")} hint={t("RuntimeHubLan.use0NoExpiry")}>
          <input type="number" min={0} value={expiresHours} onChange={(event) => setExpiresHours(Number(event.target.value))} className={CONTROL_CLASS} />
        </Field>
      </div>
      <div className="mt-4 grid gap-4 lg:grid-cols-2">
        <CheckboxGrid label={t("RuntimeHubLan.tokenScopes")} values={scopes} options={SCOPES} onChange={setScopes} />
        <CheckboxGrid label={t("RuntimeHubLan.tokenBackends")} values={backends} options={BACKENDS} onChange={setBackends} disabled={(backend) => !policy?.allowedBackends.includes(backend)} />
      </div>
      <fieldset className="mt-4">
        <legend className="mb-1.5 text-sm font-medium text-foreground">{t("RuntimeHubLan.allowedModels")}</legend>
        <p className="mb-2 text-xs text-muted">{t("RuntimeHubLan.leaveEmptyOnlyWhenClient")}</p>
        <div className="grid gap-2 sm:grid-cols-2">
          {installedModels.map((model) => (
            <label key={model.assetId} className="flex min-h-11 cursor-pointer items-center gap-2 rounded-md border border-border bg-surface-2 px-3 py-2 text-sm text-foreground">
              <input type="checkbox" checked={allowedModels.includes(model.modelId)} onChange={() => setAllowedModels(toggleItem(allowedModels, model.modelId))} className="h-4 w-4 accent-[var(--color-accent)]" />
              <span className="min-w-0 truncate">{model.displayName}</span>
            </label>
          ))}
        </div>
      </fieldset>
      <ErrorNotice message={error} />
      <div className="mt-4 flex justify-end">
        <BusyButton type="button" variant="primary" busy={busy} disabled={!policy || !clientLabel.trim() || !scopes.length || !backends.length} onClick={begin}>
          <Link2 size={15} aria-hidden="true" /> {t("RuntimeHubLan.beginPairing")}
        </BusyButton>
      </div>

      {challenge && (
        <div className="mt-4 rounded-md border border-warning/30 bg-warning-soft p-3">
          <p className="text-sm font-medium text-warning">{t("RuntimeHubLan.pairingChallenge")}</p>
          <p className="mt-1 text-xs text-warning">{t("RuntimeHubLan.expiresConfirmCodeIntendedClient", { expiresAtMs: formatDate(challenge.expiresAtMs) })}</p>
          <div className="mt-3 grid gap-3 sm:grid-cols-2">
            <Field label={t("RuntimeHubLan.challengeId")}><input readOnly value={challenge.challengeId} className={`${CONTROL_CLASS} font-mono`} /></Field>
            <Field label={t("RuntimeHubLan.pairingCode")}><input value={pairingCode} onChange={(event) => setPairingCode(event.target.value)} className={`${CONTROL_CLASS} font-mono text-lg tracking-widest`} /></Field>
          </div>
          <div className="mt-3 flex justify-end">
            <BusyButton type="button" variant="primary" busy={busy} onClick={() => void completePairing(challenge.challengeId, pairingCode, remoteAddress).catch(() => {})}>
              <Shield size={15} aria-hidden="true" /> {t("RuntimeHubLan.completePairing")}
            </BusyButton>
          </div>
        </div>
      )}

      {pairedToken && (
        <div className="mt-4">
          <SuccessNotice>
            <span className="block font-medium">{t("RuntimeHubLan.tokenCreatedCopyNowCannot")}</span>
            <code className="mt-2 block break-all rounded bg-background/60 p-2 font-mono text-xs text-foreground">{pairedToken.token}</code>
          </SuccessNotice>
          <div className="mt-2 flex flex-wrap justify-end gap-2">
            <Button type="button" className="min-h-11" onClick={() => void copyToken()}><Copy size={14} aria-hidden="true" /> {copied ? t("RuntimeHubLan.copied") : t("RuntimeHubLan.copyToken")}</Button>
            <Button type="button" className="min-h-11" onClick={dismissToken}>{t("RuntimeHubLan.iStoredSecurely")}</Button>
          </div>
        </div>
      )}
    </section>
  );
}

function TokenAndAuditPanel() {
  const { t } = useT();
  const tokens = useRuntimeHubStore((state) => state.lanTokens);
  const audit = useRuntimeHubStore((state) => state.lanAudit);
  const revokeToken = useRuntimeHubStore((state) => state.revokeToken);
  const busy = useRuntimeHubStore((state) => state.busy);
  const errors = useRuntimeHubStore((state) => state.errors);
  const [confirming, setConfirming] = useState<string | null>(null);

  return (
    <>
      <section className="rounded-lg border border-border bg-background p-4" aria-labelledby="lan-tokens-heading">
        <SectionHeading title={t("RuntimeHubLan.pairedTokens")} description={t("RuntimeHubLan.revokedTokensRemainVisibleAudit")} />
        <div className="mt-3 flex flex-col gap-2">
          {tokens.length ? tokens.map((token) => {
            const key = `lan-revoke:${token.tokenId}`;
            return (
              <div key={token.tokenId} className="rounded-md border border-border bg-surface-2 p-3">
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-2">
                      <p className="text-sm font-medium text-foreground">{token.clientLabel}</p>
                      <StatusPill tone={token.revokedAtMs ? "danger" : "success"}>{token.revokedAtMs ? t("RuntimeHubLan.revoked") : t("RuntimeHubLan.active2")}</StatusPill>
                    </div>
                    <p className="mt-1 break-all font-mono text-xs text-muted">{token.tokenId}</p>
                    <p className="mt-1 text-xs text-muted">{token.scopes.map(labelize).join(", ")} · {token.backends.map(labelize).join(", ")}</p>
                    <p className="mt-1 text-xs text-muted">{t("RuntimeHubLan.created", { createdAtMs: formatDate(token.createdAtMs) })} · {t("RuntimeHubLan.lastUsed", { lastUsedAtMs: formatDate(token.lastUsedAtMs) })} · {t("RuntimeHubLan.expires", { expiresAtMs: formatDate(token.expiresAtMs) })}</p>
                  </div>
                  {!token.revokedAtMs && (
                    confirming === token.tokenId ? (
                      <div className="flex flex-wrap gap-2">
                        <Button type="button" className="min-h-11" onClick={() => setConfirming(null)}>{t("RuntimeHubLan.keep")}</Button>
                        <BusyButton type="button" variant="danger" busy={busy[key]} onClick={() => void revokeToken(token.tokenId).then(() => setConfirming(null)).catch(() => {})}>
                          <Trash2 size={14} aria-hidden="true" /> {t("RuntimeHubLan.confirmRevoke")}
                        </BusyButton>
                      </div>
                    ) : (
                      <Button type="button" variant="danger" className="min-h-11" onClick={() => setConfirming(token.tokenId)}>{t("RuntimeHubLan.revoke")}</Button>
                    )
                  )}
                </div>
                <ErrorNotice message={errors[key]} />
              </div>
            );
          }) : <p className="rounded-md border border-dashed border-border p-4 text-center text-sm text-muted">{t("RuntimeHubLan.noPairedTokens")}</p>}
        </div>
      </section>

      <section className="rounded-lg border border-border bg-background p-4" aria-labelledby="lan-audit-heading">
        <SectionHeading title={t("RuntimeHubLan.securityAudit")} description={t("RuntimeHubLan.pairingAuthorizationRateLimitDenial")} />
        <div className="mt-3 max-h-80 overflow-auto rounded-md border border-border [overscroll-behavior:contain]">
          <table className="w-full min-w-[640px] text-left text-xs">
            <thead className="sticky top-0 bg-surface-2 text-muted">
              <tr><th className="px-3 py-2 font-medium">{t("RuntimeHubLan.time")}</th><th className="px-3 py-2 font-medium">{t("RuntimeHubLan.event")}</th><th className="px-3 py-2 font-medium">{t("RuntimeHubLan.outcome")}</th><th className="px-3 py-2 font-medium">{t("RuntimeHubLan.remote")}</th><th className="px-3 py-2 font-medium">{t("RuntimeHubLan.detail")}</th></tr>
            </thead>
            <tbody className="divide-y divide-border">
              {audit.map((event) => (
                <tr key={event.eventId} className="text-foreground">
                  <td className="whitespace-nowrap px-3 py-2 text-muted">{formatDate(event.occurredAtMs)}</td>
                  <td className="px-3 py-2">{labelize(event.kind)}</td>
                  <td className="px-3 py-2">{wordFor(event.outcome)}</td>
                  <td className="px-3 py-2 font-mono text-muted">{event.remoteAddress ?? "—"}</td>
                  <td className="max-w-xs break-words px-3 py-2 text-muted">{event.detail}</td>
                </tr>
              ))}
              {!audit.length && <tr><td colSpan={5} className="px-3 py-6 text-center text-muted">{t("RuntimeHubLan.noSecurityEventsYet")}</td></tr>}
            </tbody>
          </table>
        </div>
      </section>
    </>
  );
}

export function RuntimeHubLan() {
  const { t } = useT();
  const refreshError = useRuntimeHubStore((state) => state.errors["lan-refresh"]);
  return (
    <div role="tabpanel" id="runtime-hub-panel-lan" aria-labelledby="runtime-hub-tab-lan" className="flex flex-col gap-5">
      <SectionHeading
        title={t("RuntimeHubLan.secureLocalNetworkAccess")}
        description={t("RuntimeHubLan.exposeLocalInferenceOnlyThrough")}
      />
      <ErrorNotice message={refreshError} />
      <PolicyEditor />
      <PairingPanel />
      <TokenAndAuditPanel />
    </div>
  );
}
