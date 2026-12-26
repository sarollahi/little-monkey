import { invoke } from "@tauri-apps/api/core";
import { translate } from "./i18n";
import "./i18n/settingsTexts";

/**
 * Messaging channels, over the typed daemon bridge.
 *
 * Every call here is a fixed-argument Tauri command that wraps the same
 * `monkey channels` subcommand the terminal uses, so the rules live in one
 * place. Nothing in this file talks to a provider directly.
 */

/** Verified connection state. Written by a probe or a live event — never by
 * saving configuration. `unconfigured` is what a new account has. */
export type ChannelHealthState =
  | "unconfigured"
  | "disconnected"
  | "connecting"
  | "connected"
  | "degraded"
  | "unsupported"
  | "error";

export type AccessPolicy = "disabled" | "allow_list" | "pairing" | "open";
export type GroupActivation = "always" | "mention_only" | "disabled";

export interface ChannelAccessPolicy {
  direct: AccessPolicy;
  group: AccessPolicy;
  group_activation: GroupActivation;
}

export interface ChannelAccount {
  account_id: string;
  kind: string;
  label: string;
  enabled: boolean;
  /** Whether a credential is stored. The value itself never crosses the
   * bridge in this direction. */
  has_credential: boolean;
  /** Whether this account needs one at all. False for the helper providers,
   * whose helper holds the account, and for IRC without SASL — the daemon
   * decides, so the panel never invents a credential box nobody can fill. */
  credential_required: boolean;
  access_policy: ChannelAccessPolicy;
  health: ChannelHealthState;
  health_detail: string | null;
  last_error: string | null;
  last_probe_at_ms: number;
  non_secret_config: Record<string, unknown>;
  /**
   * Deliveries this account refused to authenticate since one last verified.
   *
   * The only symptom a rotated signing secret or a stale console URL has:
   * a delivery that fails verification earns no event row, so without this
   * the messages simply stop and every other field on the account still looks
   * correct. `last_reason` is the verifier's own code, never a body or header.
   */
  callback_rejections: { count: number; last_reason: string | null; last_at_ms: number | null };
  /**
   * How this machine recognises a message it sent coming back.
   *
   * `host_adapter` for every built-in provider: the code that reads the
   * provider's payload is the host's own, holding the account's credential.
   * An extension-backed account is the exception — the code that decides is a
   * sandboxed guest — so it must declare `provider_message_id` and supply the
   * provider's own message id, which the host matches against what it recorded
   * sending. `unsupported` means it cannot, and is what an extension built
   * before this contract existed reads as.
   */
  echo_correlation: "host_adapter" | "provider_message_id" | "unsupported";
  /**
   * True when the stored reply policy is *not* the one in force.
   *
   * An account that cannot recognise its own echo may not answer anyone, or
   * answer every message in a group: both can talk to themselves forever. The
   * ingress narrows the policy rather than refusing traffic, so this flag is
   * the only way the panel can say the stored setting is not what is running.
   */
  reply_policy_restricted: boolean;
  created_at_ms: number;
  updated_at_ms: number;
}

/** One sender the account has a decision about — waiting, approved or
 * blocked. `display_label` is the name the provider sent with their first
 * message: theirs to claim, shown, never trusted for a decision. */
export interface PendingSender {
  sender_id: string;
  state: string;
  display_label: string | null;
  requested_at_ms: number;
  expires_at_ms: number | null;
  /** The model they picked for themselves with `/model`, in the daemon's
   * one-line form (`ollama:qwen`); null means the machine's default. */
  model: string | null;
}

/** Who may talk to an account and who is waiting to, as the daemon lists them. */
export interface ChannelSenders {
  pending: PendingSender[];
  approved: PendingSender[];
  blocked: PendingSender[];
}

export interface ChannelEvent {
  event_id: string;
  direction: "inbound" | "outbound";
  conversation_id: string;
  thread_id: string | null;
  sender_id: string | null;
  disposition: string;
  ignore_reason: string | null;
  job_id: string | null;
  received_at_ms: number;
}

/** Which durable session a conversation maps onto. Matches the daemon's
 * `SessionScope`. */
export type SessionScope = "thread" | "conversation" | "sender" | "account";

/** How much of a message's identity a route pins down. Every field is
 * optional; which ones are set decides the rung the route sits on, and the
 * daemon rejects the combinations that are not on the ladder. */
export interface ChannelRouteScope {
  account_id?: string;
  kind?: string;
  conversation_id?: string;
  thread_id?: string;
  sender_id?: string;
}

/** What a matching message runs as. Mirrors the daemon's `RouteTarget`. */
export interface ChannelRouteTarget {
  recipe: string;
  params?: Record<string, string>;
  repository?: string;
  session_scope: SessionScope;
  priority: number;
  reply_to_conversation: boolean;
}

export interface ChannelRoute {
  route_id: string;
  scope: ChannelRouteScope;
  target: ChannelRouteTarget;
  enabled: boolean;
  created_at_ms: number;
  updated_at_ms: number;
}

/** The rungs of the routing ladder, most specific first — the same order
 * `resolve_route` walks. */
export const ROUTE_SPECIFICITY = [
  "sender",
  "thread",
  "conversation",
  "account",
  "channel_default",
  "global_default",
] as const;

export type RouteSpecificity = (typeof ROUTE_SPECIFICITY)[number];

/** Which rung a scope sits on, computed the same way the daemon computes it.
 * Display only — the daemon remains the authority on what a scope means. */
export function routeSpecificity(scope: ChannelRouteScope): RouteSpecificity {
  if (scope.sender_id) return "sender";
  if (scope.thread_id) return "thread";
  if (scope.conversation_id) return "conversation";
  if (scope.account_id) return "account";
  if (scope.kind) return "channel_default";
  return "global_default";
}

/** The scope and target fields `channels_add_route`/`channels_update_route`
 * accept, exactly the daemon's `RouteOptionArgs`. Sent as one object, so the
 * keys stay the daemon's snake_case rather than being renamed in flight. */
export interface RouteOptions {
  account_id?: string | null;
  conversation_id?: string | null;
  thread_id?: string | null;
  sender_id?: string | null;
  kind?: string | null;
  repository?: string | null;
  /** Recipe parameters as `name=value` strings. */
  params?: string[];
  session_scope?: SessionScope | null;
  priority?: number | null;
  /** Whether runs of this route may answer their conversation. Defaults on. */
  reply?: boolean | null;
  /** Whether the route is active. Defaults on. */
  enabled?: boolean | null;
}

/** The complete callback URL for one webhook account, as the daemon composes
 * it. `configured: false` means no public base URL is set — the frontend shows
 * `path` and says so, and never glues a host on itself. */
export interface ChannelCallback {
  account_id: string;
  configured: boolean;
  url: string | null;
  path: string;
}

/** One non-secret setting an account needs, collected as its own input.
 *
 * `type` is what the value becomes in the account row, not how it is typed:
 * the daemon parses `port` as a number and `use_sasl` as a boolean, and a
 * quoted string in either place is simply rejected. Assembling the object here
 * is what stops an operator having to hand-write JSON to configure a server. */
export interface ProviderConfigField {
  key: string;
  label: string;
  type: "text" | "number" | "boolean" | "list";
  placeholder?: string;
  /** The adapter refuses to build without it. */
  required?: boolean;
  /** Shown under the input when the value is not self-explanatory. */
  hint?: string;
}

/** Providers the app can configure, with what each one needs from the
 * operator. Rendered by the setup flow, so it is deliberately explicit about
 * prerequisites rather than assuming the user knows them. */
export interface ProviderGuide {
  kind: string;
  label: string;
  /** How inbound messages arrive, which decides whether a public callback URL
   * is part of setup at all. */
  transport: "long_poll" | "socket" | "webhook" | "helper" | "served";
  credentialLabel: string;
  whereToGetIt: string;
  docsUrl: string;
  /** Extra non-secret settings this provider needs. Never a secret: these are
   * stored in the account row, not the keychain. */
  configFields: ProviderConfigField[];
  /** True when the provider authenticates some other way and there is no
   * credential for Little Monkey to hold: Signal and iMessage speak to a
   * helper that owns the account, IRC needs a password only for SASL. */
  credentialOptional?: boolean;
  /** Platforms this provider can run on at all. Absent means anywhere. */
  requiresPlatform?: "macos";
  /** True for accounts another subsystem creates (SMS shadows a telephony
   * account). Their settings are editable here, but the add flow must not
   * offer to create one directly. */
  editOnly?: boolean;
  /** The parts the credential is made of, when it is more than one value.
   * Setup collects each one and saves them as the single JSON bundle the
   * adapter parses, so nobody has to know the wire shape. Omitted means the
   * credential is one value pasted whole. A part marked optional may be left
   * empty: the adapter falls back on another part (email reuses the IMAP
   * password for SMTP), and the empty key is dropped from the bundle. */
  secretFields?: { key: string; label: string; optional?: boolean }[];
}

export const PROVIDER_GUIDES: ProviderGuide[] = [
  { kind: "telegram", label: "Telegram", transport: "long_poll", get credentialLabel() { return translate("ChannelsClient.botToken"); }, get whereToGetIt() { return translate("ChannelsClient.createBotBotfatherCopyToken"); }, docsUrl: "https://core.telegram.org/bots#how-do-i-create-a-bot", configFields: [] },
  { kind: "discord", label: "Discord", transport: "socket", get credentialLabel() { return translate("ChannelsClient.botToken"); }, get whereToGetIt() { return translate("ChannelsClient.discordDeveloperPortalApplicationBot"); }, docsUrl: "https://discord.com/developers/docs/topics/gateway", configFields: [] },
  { kind: "slack", label: "Slack", transport: "socket", get credentialLabel() { return translate("ChannelsClient.botAppTokensJson"); }, get whereToGetIt() { return translate("ChannelsClient.slackApiAppOauthXoxb"); }, docsUrl: "https://api.slack.com/apis/socket-mode", configFields: [] },
  {
    kind: "mattermost", label: "Mattermost", transport: "socket", get credentialLabel() { return translate("ChannelsClient.personalAccessToken"); },
    get whereToGetIt() { return translate("ChannelsClient.mattermostProfileSecurityPersonalAccess"); },
    docsUrl: "https://developers.mattermost.com/integrate/reference/personal-access-token/",
    configFields: [
      { key: "base_url", get label() { return translate("ChannelsClient.serverUrl"); }, type: "text", required: true, placeholder: "https://chat.example.com", get hint() { return translate("ChannelsClient.ownServersOriginPlainHttp"); } },
    ],
  },
  {
    kind: "irc", label: "IRC", transport: "socket", get credentialLabel() { return translate("ChannelsClient.saslPassword"); }, credentialOptional: true,
    get whereToGetIt() { return translate("ChannelsClient.accountPasswordRegisteredNetworksService"); },
    docsUrl: "https://ircv3.net/specs/extensions/sasl-3.1",
    configFields: [
      { key: "server", get label() { return translate("ChannelsClient.server"); }, type: "text", required: true, placeholder: "irc.libera.chat" },
      { key: "port", get label() { return translate("ChannelsClient.port"); }, type: "number", placeholder: "6697", get hint() { return translate("ChannelsClient.tlsAlwaysUsed6697Usual"); } },
      { key: "nick", get label() { return translate("ChannelsClient.nickname"); }, type: "text", required: true, placeholder: "littlemonkey" },
      { key: "channels", get label() { return translate("ChannelsClient.channelsJoin"); }, type: "list", placeholder: "#room-one, #room-two" },
      { key: "use_sasl", get label() { return translate("ChannelsClient.logSasl"); }, type: "boolean" },
      { key: "sasl_username", get label() { return translate("ChannelsClient.saslAccountOptional"); }, type: "text", placeholder: "littlemonkey", get hint() { return translate("ChannelsClient.accountNameRegisteredNetworksServices"); } },
    ],
  },
  {
    // Socket, not long-poll: the SDK holds `/sync` open in a background task
    // and dispatches to handlers, which is the same shape as Discord's gateway
    // and Mattermost's WebSocket. The daemon's own capability says
    // `InboundTransport::Socket`, and there is one truthful answer.
    kind: "matrix", label: "Matrix", transport: "socket", get credentialLabel() { return translate("ChannelsClient.accessToken"); },
    get whereToGetIt() { return translate("ChannelsClient.ownHomeserverAccountsAccessToken"); },
    docsUrl: "https://spec.matrix.org/latest/client-server-api/",
    configFields: [
      { key: "homeserver_url", get label() { return translate("ChannelsClient.homeserver"); }, type: "text", required: true, placeholder: "https://matrix.example.org" },
      { key: "user_id", get label() { return translate("ChannelsClient.userId"); }, type: "text", required: true, placeholder: "@you:example.org" },
      { key: "device_id", get label() { return translate("ChannelsClient.deviceIdOptional"); }, type: "text", placeholder: "ABCDEFGHIJ", get hint() { return translate("ChannelsClient.sessionAccessTokenBelongsOther"); } },
    ],
  },
  {
    kind: "signal", label: "Signal", transport: "helper", get credentialLabel() { return translate("ChannelsClient.noneSignalCliHoldsAccount"); }, credentialOptional: true,
    get whereToGetIt() { return translate("ChannelsClient.installSignalCliYourselfRegister"); },
    docsUrl: "https://github.com/AsamK/signal-cli#installation",
    configFields: [
      { key: "helper_path", label: "signal-cli path", type: "text", required: true, placeholder: "/usr/local/bin/signal-cli" },
      { key: "account", get label() { return translate("ChannelsClient.registeredNumber"); }, type: "text", required: true, placeholder: "+15550000000", get hint() { return translate("ChannelsClient.numberSignalCliRegisteredLinked"); } },
    ],
  },
  {
    kind: "imessage", label: "iMessage", transport: "helper", get credentialLabel() { return translate("ChannelsClient.noneMacosHoldsAccount"); }, credentialOptional: true, requiresPlatform: "macos",
    whereToGetIt: "macOS only, using the Mac you are already signed in to Messages on. Install little-monkey-imessage-helper and grant it two normal macOS permissions: Full Disk Access, so the Messages database can be read, and Automation for Messages, so replies can be sent. Both are checked for real \u2014 health tells you which one is still missing, and whether Messages has a usable account \u2014 rather than assumed from the helper being installed. The helper holds both permissions; Little Monkey itself never opens the Messages database, never sends an Apple event, and never learns where an attachment is stored. Nothing disables SIP, injects into Messages, or asks for your Apple ID password.",
    docsUrl: "https://support.apple.com/guide/messages/welcome/mac",
    configFields: [
      { key: "handle", get label() { return translate("ChannelsClient.imessageHandle"); }, type: "text", required: true, placeholder: "you@example.com" },
      { key: "helper_path", get label() { return translate("ChannelsClient.helperPath"); }, type: "text", required: true, placeholder: "/usr/local/bin/little-monkey-imessage-helper", get hint() { return translate("ChannelsClient.whereInstalledHelperHealthReports"); } },
    ],
  },
  { kind: "whatsapp", label: "WhatsApp", transport: "webhook", get credentialLabel() { return translate("ChannelsClient.whatsappCredentials"); }, get whereToGetIt() { return translate("ChannelsClient.metaDevelopersAppWhatsappApi"); }, docsUrl: "https://developers.facebook.com/docs/whatsapp/cloud-api", configFields: [{ key: "phone_number_id", get label() { return translate("ChannelsClient.phoneNumberId"); }, type: "text", required: true }], secretFields: [{ key: "access_token", get label() { return translate("ChannelsClient.accessToken"); } }, { key: "app_secret", get label() { return translate("ChannelsClient.appSecret"); } }, { key: "verify_token", get label() { return translate("ChannelsClient.verifyTokenChoose"); } }] },
  { kind: "line", label: "LINE", transport: "webhook", get credentialLabel() { return translate("ChannelsClient.lineCredentials"); }, get whereToGetIt() { return translate("ChannelsClient.lineDevelopersConsoleChannelMessaging"); }, docsUrl: "https://developers.line.biz/en/docs/messaging-api/", configFields: [], secretFields: [{ key: "channel_access_token", get label() { return translate("ChannelsClient.channelAccessToken"); } }, { key: "channel_secret", get label() { return translate("ChannelsClient.channelSecret"); } }] },
  { kind: "teams", label: "Microsoft Teams", transport: "webhook", get credentialLabel() { return translate("ChannelsClient.clientSecret"); }, get whereToGetIt() { return translate("ChannelsClient.azureBotResourceConfigurationMicrosoft"); }, docsUrl: "https://learn.microsoft.com/azure/bot-service/", configFields: [{ key: "app_id", get label() { return translate("ChannelsClient.microsoftAppId"); }, type: "text", required: true }, { key: "tenant_id", get label() { return translate("ChannelsClient.tenantId"); }, type: "text", required: true }], secretFields: [{ key: "app_password", get label() { return translate("ChannelsClient.clientSecret"); } }] },
  { kind: "google_chat", label: "Google Chat", transport: "webhook", get credentialLabel() { return translate("ChannelsClient.serviceAccountKeyPasteWhole"); }, get whereToGetIt() { return translate("ChannelsClient.googleCloudConsoleChatApi"); }, docsUrl: "https://developers.google.com/chat/api/guides/auth", configFields: [{ key: "project_number", get label() { return translate("ChannelsClient.projectNumber"); }, type: "text", required: true, placeholder: "123456789012", get hint() { return translate("ChannelsClient.cloudProjectNumberShownChat"); } }, { key: "bot_user_name", get label() { return translate("ChannelsClient.botUserNameOptional"); }, type: "text", placeholder: "users/1234567890", get hint() { return translate("ChannelsClient.appsOwnChatUserResource"); } }] },
  {
    kind: "sms", label: "SMS", transport: "webhook", get credentialLabel() { return translate("ChannelsClient.noneHereCarrierCredentialLives"); }, credentialOptional: true, editOnly: true,
    get whereToGetIt() { return translate("ChannelsClient.smsAccountCreatedAutomaticallyTelephony"); },
    docsUrl: "https://www.twilio.com/docs/usage/webhooks/sms-webhooks",
    configFields: [
      { key: "webhook_public_key", get label() { return translate("ChannelsClient.webhookPublicKeyOptional"); }, type: "text", get hint() { return translate("ChannelsClient.carriersSigningKeyInboundWebhook"); } },
      { key: "session_scope", get label() { return translate("ChannelsClient.sessionScopeOptional"); }, type: "text", placeholder: "conversation", get hint() { return translate("ChannelsClient.whichDurableSessionTextThread"); } },
    ],
  },
  {
    kind: "email", get label() { return translate("ChannelsClient.email"); }, transport: "long_poll", get credentialLabel() { return translate("ChannelsClient.mailboxPasswordsJson"); },
    secretFields: [
      { key: "imap_password", get label() { return translate("ChannelsClient.imapPassword"); } },
      { key: "smtp_password", get label() { return translate("ChannelsClient.smtpPasswordLeaveEmptyReuse"); }, optional: true },
    ],
    get whereToGetIt() { return translate("ChannelsClient.ownMailboxUseAppPassword"); },
    docsUrl: "https://datatracker.ietf.org/doc/html/rfc5322",
    configFields: [
      { key: "imap_host", get label() { return translate("ChannelsClient.imapServer"); }, type: "text", required: true, placeholder: "imap.example.org" },
      { key: "imap_port", get label() { return translate("ChannelsClient.imapPort"); }, type: "number", placeholder: "993", get hint() { return translate("ChannelsClient.implicitTlsOnly993Usual"); } },
      { key: "smtp_host", get label() { return translate("ChannelsClient.smtpServer"); }, type: "text", required: true, placeholder: "smtp.example.org" },
      { key: "smtp_port", get label() { return translate("ChannelsClient.smtpPort"); }, type: "number", placeholder: "465", get hint() { return translate("ChannelsClient.implicitTlsOnly465Usual"); } },
      { key: "username", get label() { return translate("ChannelsClient.loginName"); }, type: "text", required: true, placeholder: "you@example.org" },
      { key: "from_address", get label() { return translate("ChannelsClient.sendReplies"); }, type: "text", required: true, placeholder: "you@example.org", get hint() { return translate("ChannelsClient.addressRepliesSentOneUsed"); } },
      { key: "mailbox", get label() { return translate("ChannelsClient.mailboxOptional"); }, type: "text", placeholder: "INBOX", get hint() { return translate("ChannelsClient.whichFolderPolledDefaultsInbox"); } },
      { key: "tls_ca_file", get label() { return translate("ChannelsClient.extraCaCertificateFileOptional"); }, type: "text", placeholder: "/etc/ssl/certs/my-mail-ca.pem", get hint() { return translate("ChannelsClient.pemFileCertificateAuthoritiesTrust"); } },
    ],
  },
  {
    kind: "home_assistant", get label() { return translate("ChannelsClient.homeAssistant"); }, transport: "socket", get credentialLabel() { return translate("ChannelsClient.longLivedAccessToken"); },
    get whereToGetIt() { return translate("ChannelsClient.homeAssistantProfileSecurityLong"); },
    docsUrl: "https://developers.home-assistant.io/docs/api/websocket/",
    configFields: [
      { key: "base_url", get label() { return translate("ChannelsClient.serverUrl"); }, type: "text", required: true, placeholder: "https://ha.example.org", get hint() { return translate("ChannelsClient.ownInstancesOriginNoPath"); } },
      { key: "notify_service", get label() { return translate("ChannelsClient.notifyService"); }, type: "text", required: true, placeholder: "mobile_app_pixel", get hint() { return translate("ChannelsClient.bareServiceNameUnderNotify"); } },
      { key: "event_type", get label() { return translate("ChannelsClient.eventTypeOptional"); }, type: "text", placeholder: "little_monkey_message", get hint() { return translate("ChannelsClient.eventAutomationFiresDefaultsLittle"); } },
    ],
  },
  {
    kind: "webchat", get label() { return translate("ChannelsClient.webChat"); }, transport: "served", credentialOptional: true,
    get credentialLabel() { return translate("ChannelsClient.noneVisitorsPairLikeAny"); },
    get whereToGetIt() { return translate("ChannelsClient.chatPageAppServesResident"); },
    docsUrl: "https://github.com/sarollahi/little-monkey/blob/develop/docs/messaging-devices-and-phones.md",
    configFields: [
      { key: "public", get label() { return translate("ChannelsClient.answerNonLoopbackVisitors"); }, type: "boolean", get hint() { return translate("ChannelsClient.offDefaultTheseRoutesCarry"); } },
    ],
  },
  {
    // One entry for every extension-backed provider, because the persisted
    // kind is a *kind*: which installation and which of its channel
    // capabilities an account belongs to is the account's own configuration,
    // validated on write and re-resolved on every use.
    kind: "extension", get label() { return translate("ChannelsClient.executableExtension"); }, transport: "long_poll",
    get credentialLabel() { return translate("ChannelsClient.noneHereExtensionHoldsOwn"); },
    credentialOptional: true,
    get whereToGetIt() { return translate("ChannelsClient.installChannelExtensionUnderSettings"); },
    docsUrl: "https://github.com/sarollahi/little-monkey/blob/develop/docs/executable-extensions.md",
    configFields: [
      { key: "extension_id", get label() { return translate("ChannelsClient.extension"); }, type: "text", required: true, placeholder: "dev.example.chat", get hint() { return translate("ChannelsClient.installedExtensionSpeaksAccountBoth"); } },
      { key: "capability_id", get label() { return translate("ChannelsClient.channelCapability"); }, type: "text", required: true, placeholder: "room", get hint() { return translate("ChannelsClient.whichExtensionsDeclaredChannelCapabiliti"); } },
    ],
  },
];

/** Keys every account accepts regardless of provider: the per-account
 * attachment knobs the daemon's `AttachmentLimits::for_account` reads. They
 * bound what one inbound message may cost and what one outbound reply may
 * carry, so they are edited in the account's advanced section rather than
 * hidden behind the terminal. */
export const UNIVERSAL_CONFIG_FIELDS: ProviderConfigField[] = [
  { key: "max_attachment_bytes", get label() { return translate("ChannelsClient.maxAttachmentSizeBytes"); }, type: "number", placeholder: "16777216", get hint() { return translate("ChannelsClient.perFileInboundOutboundApplication"); } },
  { key: "max_attachment_excerpt_chars", get label() { return translate("ChannelsClient.maxTextExcerptCharacters"); }, type: "number", placeholder: "4000", get hint() { return translate("ChannelsClient.howMuchInboundTextFile"); } },
  { key: "max_listed_attachments", get label() { return translate("ChannelsClient.maxAttachmentsPerMessage"); }, type: "number", placeholder: "8", get hint() { return translate("ChannelsClient.howManyFilesOneMessage"); } },
];

/** Every non-secret setting an account of this kind can hold: the provider's
 * own schema plus the universal attachment knobs. Exactly what the daemon's
 * `validate_non_secret_config` accepts — the contract test holds the two
 * sides together. */
export function editableConfigFields(kind: string): ProviderConfigField[] {
  const guide = PROVIDER_GUIDES.find((entry) => entry.kind === kind);
  return [...(guide?.configFields ?? []), ...UNIVERSAL_CONFIG_FIELDS];
}

/** Turn what the operator typed into the account row's settings object.
 *
 * Empty values are left out entirely rather than stored as `""`: every adapter
 * treats a missing key and a blank one the same way, and an absent key is the
 * one that produces the adapter's own "is missing X" message instead of a
 * confusing validation failure further in. Numbers and booleans are converted
 * here because the daemon parses them by type, not by string. */
export function buildProviderConfig(
  fields: ProviderConfigField[],
  values: Record<string, string>,
): Record<string, unknown> {
  const config: Record<string, unknown> = {};
  for (const field of fields) {
    const raw = (values[field.key] ?? "").trim();
    if (field.type === "boolean") {
      if (raw === "true") config[field.key] = true;
      continue;
    }
    if (raw.length === 0) continue;
    if (field.type === "number") {
      const parsed = Number(raw);
      if (Number.isFinite(parsed)) config[field.key] = parsed;
      continue;
    }
    if (field.type === "list") {
      const entries = raw.split(",").map((entry) => entry.trim()).filter((entry) => entry.length > 0);
      if (entries.length > 0) config[field.key] = entries;
      continue;
    }
    config[field.key] = raw;
  }
  return config;
}

/** Which required settings are still blank, so the form can say so before the
 * daemon has to. */
export function missingRequiredConfig(
  fields: ProviderConfigField[],
  values: Record<string, string>,
): string[] {
  return fields
    .filter((field) => field.required && (values[field.key] ?? "").trim().length === 0)
    .map((field) => field.label);
}

export const channelsList = () => invoke<{ accounts: ChannelAccount[] }>("channels_list");
export const channelsAdd = (kind: string, label: string, config: string | null) =>
  invoke<ChannelAccount>("channels_add", { kind, label, config });
export const channelsProbe = (accountId: string) =>
  invoke<{ account_id: string; health: ChannelHealthState; detail: string | null; last_error: string | null }>(
    "channels_probe",
    { accountId },
  );
export const channelsEnable = (accountId: string, enabled: boolean) =>
  invoke<void>("channels_enable", { accountId, enabled });
export const channelsSetCredential = (accountId: string, secret: string) =>
  invoke<void>("channels_set_credential", { accountId, secret });
export const channelsSetPolicy = (
  accountId: string,
  direct: AccessPolicy | null,
  group: AccessPolicy | null,
  activation: GroupActivation | null,
) => invoke<void>("channels_set_policy", { accountId, direct, group, activation });
export const channelsSenders = (accountId: string) =>
  invoke<ChannelSenders>("channels_senders", { accountId });
export const channelsDecideSender = (accountId: string, senderId: string, approve: boolean) =>
  invoke<void>("channels_decide_sender", { accountId, senderId, approve });
/** Forget a sender: their approval or block, their model pick, and that they
 * were greeted. Their next message meets the pairing challenge afresh. */
export const channelsForgetSender = (accountId: string, senderId: string) =>
  invoke<void>("channels_forget_sender", { accountId, senderId });
export const channelsRoutes = () => invoke<{ routes: ChannelRoute[] }>("channels_routes");
export const channelsAddRoute = (recipe: string, options: RouteOptions) =>
  invoke<{ route: ChannelRoute }>("channels_add_route", { recipe, options });
export const channelsUpdateRoute = (routeId: string, recipe: string, options: RouteOptions) =>
  invoke<{ route: ChannelRoute }>("channels_update_route", { routeId, recipe, options });
export const channelsEnableRoute = (routeId: string, enabled: boolean) =>
  invoke<void>("channels_enable_route", { routeId, enabled });
export const channelsRemoveRoute = (routeId: string) => invoke<void>("channels_remove_route", { routeId });
export const channelsEvents = (accountId: string, limit = 20) =>
  invoke<{ events: ChannelEvent[] }>("channels_events", { accountId, limit });
export const channelsRemove = (accountId: string) => invoke<void>("channels_remove", { accountId });
/** Replace an existing account's non-secret settings and/or label. The
 * credential is untouched: it does not travel through this command in either
 * direction. */
export const channelsSetConfig = (
  accountId: string,
  config: string | null,
  label: string | null,
) => invoke<ChannelAccount>("channels_set_config", { accountId, config, label });
export const channelsCallbackUrl = (accountId: string) =>
  invoke<ChannelCallback>("channels_callback_url", { accountId });
export const channelsSetPublicUrl = (url: string | null) =>
  invoke<void>("channels_set_public_url", { url });

/** Mirrors the Rust `callback_exposure::ExposureMode` exactly. */
export type ExposureMode = "manual" | "managed_tunnel";

/** Mirrors the Rust `callback_exposure::TunnelProvider` exactly. A closed set:
 * the daemon builds the argv from its own template and the operator supplies a
 * validated path, so this is never a command. */
export type TunnelProvider = "cloudflared";

/** Mirrors the Rust `callback_exposure::ExposureState` exactly.
 *
 * Every value is a different thing to do about it, which is why they are not
 * collapsed into "ok" and "broken": a missing helper, a missing credential and
 * a rejected credential need three different sentences. Only `connected` means
 * the tunnel client holds a live connection to its provider's edge — the
 * transport half. Whether the operator's hostname routes to this machine is set
 * in their provider's dashboard and is not observable from here. */
export type ExposureState =
  | "not_configured"
  | "helper_missing"
  | "credential_missing"
  | "connecting"
  | "connected"
  | "degraded"
  | "reconnecting"
  | "authentication_failed"
  | "public_url_unavailable"
  | "stopped";

/** Mirrors the Rust `callback_exposure::ExposureStatus` exactly.
 *
 * Note what is not on it: no token, no argv, no pid. `credentialStored` is a
 * boolean about whether the keychain holds something, which is the most the
 * frontend is ever told about a secret. */
export interface ExposureStatus {
  mode: ExposureMode;
  provider?: TunnelProvider;
  state: ExposureState;
  publicBase?: string;
  credentialStored: boolean;
  executable?: string;
  lastError?: string;
  restarts: number;
  sinceMs?: number;
}

export const channelsExposureStatus = () =>
  invoke<ExposureStatus>("channels_exposure_status");
export const channelsExposureManual = () => invoke<void>("channels_exposure_manual");
export const channelsExposureSetTunnel = (
  provider: TunnelProvider,
  hostname: string,
  executable: string,
  metricsPort: number | null,
) =>
  invoke<void>("channels_exposure_set_tunnel", {
    provider,
    hostname,
    executable,
    metricsPort,
  });
/** The token goes straight to the OS keychain. It is never stored in React
 * state beyond the keystroke that submits it, and never comes back. */
export const channelsExposureSetToken = (token: string) =>
  invoke<void>("channels_exposure_set_token", { token });
export const channelsExposureClearToken = () => invoke<void>("channels_exposure_clear_token");

/** One sentence per state, in the operator's terms rather than the daemon's.
 *
 * A pure function so a test can assert every state is covered — a state that
 * fell through to a default would render as a blank line exactly when
 * something was wrong. */
export function describeExposure(status: ExposureStatus): { tone: "ok" | "warn" | "bad"; text: string } {
  switch (status.state) {
    case "connected":
      // The transport, and only the transport. Whether the hostname routes here
      // is set in the operator's own dashboard and nothing local can see it.
      return {
        tone: "ok",
        text: translate("ChannelsClient.tunnelConnectedProvidersEdgeHostname"),
      };
    case "connecting":
      return { tone: "warn", text: translate("ChannelsClient.startingTunnel") };
    case "reconnecting":
      return {
        tone: "warn",
        text: translate(status.restarts === 1 ? "ChannelsClient.reconnectingAfterRestart" : "ChannelsClient.reconnectingAfterRestarts", { restarts: status.restarts }),
      };
    case "degraded":
      return { tone: "warn", text: translate("ChannelsClient.runningButHasNotReported") };
    case "helper_missing":
      return { tone: "bad", text: translate("ChannelsClient.tunnelClientNotPathGiven") };
    case "credential_missing":
      return { tone: "bad", text: translate("ChannelsClient.noTunnelTokenStoredYet") };
    case "authentication_failed":
      return { tone: "bad", text: translate("ChannelsClient.tunnelProviderRejectedStoredToken") };
    case "public_url_unavailable":
      return { tone: "bad", text: translate("ChannelsClient.noHostnameSetSoThere") };
    case "stopped":
      return { tone: "warn", text: translate("ChannelsClient.stoppedNothingExposingMachine") };
    case "not_configured":
      return { tone: "ok", text: translate("ChannelsClient.publishUrlMachineYourself") };
  }
}

/** Whether this provider needs the operator to expose a public callback URL
 * on the channels listener. Setup asks for one only when it is genuinely
 * required. SMS is webhook-delivered too, but to the telephony listener —
 * its callback belongs to the telephony account, and showing the channels
 * path for it would hand the operator a URL nothing answers. */
export function needsPublicCallback(kind: string): boolean {
  return (
    kind !== "sms" && PROVIDER_GUIDES.find((guide) => guide.kind === kind)?.transport === "webhook"
  );
}

/** Merge edited guide fields back over an account's stored settings.
 *
 * `channels set-config` replaces the settings object wholesale, so anything
 * the panel does not render has to be carried across explicitly — an account
 * configured from the terminal can hold keys no provider guide describes
 * (per-account attachment limits, say), and silently dropping them on an
 * unrelated edit would be a data loss the operator never asked for. */
export function mergeProviderConfig(
  existing: Record<string, unknown>,
  fields: ProviderConfigField[],
  values: Record<string, string>,
): Record<string, unknown> {
  const edited = buildProviderConfig(fields, values);
  const untouched = Object.fromEntries(
    Object.entries(existing).filter(([key]) => !fields.some((field) => field.key === key)),
  );
  return { ...untouched, ...edited };
}

/** An account's stored settings as the edit form's string values, so the form
 * starts from what is actually configured rather than blank. */
export function configFormValues(
  fields: ProviderConfigField[],
  config: Record<string, unknown>,
): Record<string, string> {
  const values: Record<string, string> = {};
  for (const field of fields) {
    const value = config[field.key];
    if (value === undefined || value === null) {
      values[field.key] = field.type === "boolean" ? "false" : "";
    } else if (Array.isArray(value)) {
      values[field.key] = value.join(", ");
    } else {
      values[field.key] = String(value);
    }
  }
  return values;
}
