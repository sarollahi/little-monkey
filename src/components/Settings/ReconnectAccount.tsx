import { useEffect, useRef, useState } from "react";
import { Button, StatusPill } from "../ui";
import { errorMessage } from "../../lib/errors";
import { useT, shownError } from "../../lib/i18n";
import "../../lib/i18n/settingsTexts";
import {
  useConnectorsStore,
  type ConnectorAccount,
  type ConnectorOAuthPhase,
  type ConnectorOAuthProvider,
} from "../../store/connectorsStore";
import { CONNECTOR_OAUTH_DONE, CONNECTOR_OAUTH_PHASE_TONE } from "./connectorOAuthPhase";

const FIELD =
  "h-8 rounded-md border border-border bg-surface px-2.5 font-mono text-sm text-foreground placeholder:font-sans placeholder:text-faint focus:outline-none focus:ring-2 focus:ring-accent";

/** The client ID and secret of the app that the user registered at a provider. */
export function OAuthAppFields({ secret, clientId, clientSecret, onClientId, onClientSecret }: {
  secret: "required" | "optional" | "never";
  clientId: string;
  clientSecret: string;
  onClientId: (value: string) => void;
  onClientSecret: (value: string) => void;
}) {
  const { t } = useT();
  return (
    <>
      <input
        type="text"
        value={clientId}
        onChange={(event) => onClientId(event.target.value)}
        placeholder={t("ConnectorsPanel.oauthClientIdPlaceholder")}
        aria-label={t("ConnectorsPanel.oauthClientIdPlaceholder")}
        autoComplete="off"
        className={FIELD}
      />
      {secret !== "never" && (
        <input
          type="password"
          value={clientSecret}
          onChange={(event) => onClientSecret(event.target.value)}
          placeholder={t("ConnectorsPanel.oauthClientSecretPlaceholder")}
          aria-label={t("ConnectorsPanel.oauthClientSecretPlaceholder")}
          autoComplete="off"
          className={FIELD}
        />
      )}
      <p className="text-[11px] leading-4 text-muted">{t(`ConnectorsPanel.oauthSecretHint_${secret}`)}</p>
    </>
  );
}

/** Whether an app is saved for `provider`: `null` until that is known. */
export function useRegisteredApp(provider: ConnectorOAuthProvider): boolean | null {
  const oauthRegistered = useConnectorsStore((s) => s.oauthRegistered);
  const [registered, setRegistered] = useState<boolean | null>(null);
  useEffect(() => {
    let current = true;
    oauthRegistered(provider)
      // Not knowing it only means that the fields are shown.
      .catch(() => false)
      .then((is) => current && setRegistered(is));
    return () => {
      current = false;
    };
  }, [oauthRegistered, provider]);
  return registered;
}

/** Signs in again for an account that exists. With a saved app that is the
 * browser and nothing else, so it starts by itself. */
export function OAuthReconnect({ account, secret, onDone }: {
  account: ConnectorAccount;
  secret: "required" | "optional" | "never";
  onDone: () => void;
}) {
  const { t } = useT();
  const provider = account.provider as ConnectorOAuthProvider;
  const oauthReconnect = useConnectorsStore((s) => s.oauthReconnect);
  const oauthCancel = useConnectorsStore((s) => s.oauthCancel);
  const status = useConnectorsStore((s) => s.oauthStatus[provider]);
  const registered = useRegisteredApp(provider);

  const [changesApp, setChangesApp] = useState(false);
  const [clientId, setClientId] = useState("");
  const [clientSecret, setClientSecret] = useState("");
  const [connecting, setConnecting] = useState(false);
  const [attempted, setAttempted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const started = useRef(false);

  const phase: ConnectorOAuthPhase = status?.phase ?? "idle";
  const showsFields = registered === false || changesApp;

  async function signIn() {
    setConnecting(true);
    setAttempted(true);
    setError(null);
    try {
      await oauthReconnect({
        id: account.id,
        provider,
        clientId: clientId.trim() || undefined,
        clientSecret: clientSecret.trim() || undefined,
      });
      onDone();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setConnecting(false);
    }
  }

  useEffect(() => {
    if (!registered || started.current) return;
    started.current = true;
    void signIn();
    // Only once, when it is known that an app is saved.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [registered]);

  return (
    <div className="mt-2 flex flex-col gap-2 rounded-md bg-surface-2 p-2.5">
      <p className="text-xs leading-5 text-muted">
        {t("ConnectorsPanel.reconnectOauthHint", { identity: account.identity ?? account.label })}
      </p>
      {showsFields && (
        <OAuthAppFields
          secret={secret}
          clientId={clientId}
          clientSecret={clientSecret}
          onClientId={setClientId}
          onClientSecret={setClientSecret}
        />
      )}
      {attempted && phase !== "idle" && (
        <div>
          <StatusPill tone={CONNECTOR_OAUTH_PHASE_TONE[phase] ?? "neutral"}>{t(`McpPanel.oauthPhase_${phase}`)}</StatusPill>
        </div>
      )}
      {error && <p className="text-xs text-danger">{shownError(error)}</p>}
      <div className="flex justify-end gap-2">
        {registered && !changesApp && !connecting && (
          <Button variant="ghost" size="sm" onClick={() => setChangesApp(true)}>
            {t("ConnectorsPanel.oauthChangeAppButton")}
          </Button>
        )}
        {connecting && !CONNECTOR_OAUTH_DONE.includes(phase) ? (
          <Button variant="ghost" size="sm" onClick={() => void oauthCancel(provider)}>
            {t("ConnectorsPanel.oauthCancelButton")}
          </Button>
        ) : (
          <Button variant="ghost" size="sm" onClick={onDone} disabled={connecting}>
            {t("ConnectorsPanel.cancelButton")}
          </Button>
        )}
        <Button
          size="sm"
          onClick={() => void signIn()}
          disabled={connecting || registered === null || (registered === false && !clientId.trim())}
        >
          {connecting ? t("ConnectorsPanel.connectingButton") : t("ConnectorsPanel.reconnectSignInButton")}
        </Button>
      </div>
    </div>
  );
}

/** Takes a new token for a Slack, Notion, Jira or S3 account. */
export function TokenReconnect({ account, tokenPlaceholderKey, onDone }: {
  account: ConnectorAccount;
  tokenPlaceholderKey: string;
  onDone: () => void;
}) {
  const { t } = useT();
  const replaceToken = useConnectorsStore((s) => s.replaceToken);
  const isS3 = account.provider === "s3";
  const [accessKey, setAccessKey] = useState(account.connection?.access_key ?? "");
  const [token, setToken] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function save() {
    setSaving(true);
    setError(null);
    try {
      await replaceToken({ id: account.id, token: token.trim(), accessKey: isS3 ? accessKey.trim() : undefined });
      onDone();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="mt-2 flex flex-col gap-2 rounded-md bg-surface-2 p-2.5">
      <p className="text-xs leading-5 text-muted">{t("ConnectorsPanel.reconnectTokenHint")}</p>
      {isS3 && (
        <input
          type="text"
          value={accessKey}
          onChange={(event) => setAccessKey(event.target.value)}
          placeholder={t("ConnectorsPanel.s3AccessKeyPlaceholder")}
          aria-label={t("ConnectorsPanel.s3AccessKeyPlaceholder")}
          autoComplete="off"
          className={FIELD}
        />
      )}
      <input
        type="password"
        value={token}
        onChange={(event) => setToken(event.target.value)}
        placeholder={t(tokenPlaceholderKey)}
        aria-label={t(tokenPlaceholderKey)}
        autoComplete="off"
        className={FIELD}
      />
      {error && <p className="text-xs text-danger">{shownError(error)}</p>}
      <div className="flex justify-end gap-2">
        <Button variant="ghost" size="sm" onClick={onDone} disabled={saving}>
          {t("ConnectorsPanel.cancelButton")}
        </Button>
        <Button
          size="sm"
          onClick={() => void save()}
          disabled={saving || !token.trim() || (isS3 && !accessKey.trim())}
        >
          {saving ? t("ConnectorsPanel.verifyingButton") : t("ConnectorsPanel.verifyAndSaveButton")}
        </Button>
      </div>
    </div>
  );
}
