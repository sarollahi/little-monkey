// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

const backend = vi.hoisted(() => ({
  registered: true,
  refusal: null as string | null,
  calls: [] as { command: string; args: Record<string, unknown> }[],
}));
vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => true,
  invoke: async (command: string, args: Record<string, unknown> = {}) => {
    backend.calls.push({ command, args });
    if (command === "connectors_oauth_registered") return backend.registered;
    if (command === "connectors_oauth_redirect_uri") return "http://127.0.0.1:50000/";
    if (command === "connectors_list") return [];
    if (command === "connectors_readable") return {};
    if (backend.refusal) throw backend.refusal;
    return {};
  },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}) }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn(async () => {}) }));

import { openUrl } from "@tauri-apps/plugin-opener";
import { AccountRow, OAUTH_PROVIDERS, OAuthConnectForm } from "./ConnectorsPanel";
import type { ConnectorAccount, ConnectorProvider } from "../../store/connectorsStore";

const account = (provider: ConnectorProvider, more: Partial<ConnectorAccount> = {}): ConnectorAccount => ({
  id: "id-1", provider, label: "Work", scopes: [], credential_ref: null, identity: "ada@example.com",
  created_at: 1, last_verified_at: 1, last_error: null, connection: null, ...more,
});
const called = (command: string) => backend.calls.filter((call) => call.command === command).map((call) => call.args);
const button = (name: string) => screen.queryByRole("button", { name }) as HTMLButtonElement | null;

beforeEach(() => {
  backend.registered = true;
  backend.refusal = null;
  backend.calls = [];
});
afterEach(cleanup);

it("signs in again with one click when an app is saved", async () => {
  render(<AccountRow account={account("google_drive")} />);
  fireEvent.click(button("Reconnect")!);
  await waitFor(() => expect(called("connectors_oauth_reconnect")).toHaveLength(1));
  expect(called("connectors_oauth_reconnect")[0]).toEqual({ id: "id-1", client_id: null, client_secret: null });
  // It is done, so the form is gone and the button is back.
  await waitFor(() => expect(button("Reconnect")).not.toBeNull());
});

it("asks for the app when none is saved", async () => {
  backend.registered = false;
  render(<AccountRow account={account("google_drive")} />);
  fireEvent.click(button("Reconnect")!);
  const clientId = await screen.findByLabelText(/OAuth client ID/);
  expect(button("Sign in")!.disabled).toBe(true);
  expect(called("connectors_oauth_reconnect")).toEqual([]);
  fireEvent.change(clientId, { target: { value: " new-app " } });
  fireEvent.click(button("Sign in")!);
  await waitFor(() => expect(called("connectors_oauth_reconnect")).toHaveLength(1));
  expect(called("connectors_oauth_reconnect")[0].client_id).toBe("new-app");
});

it("says why it was refused and lets the user try again", async () => {
  backend.refusal = "This is 'bob@example.com', but the account 'Work' belongs to 'ada@example.com'.";
  render(<AccountRow account={account("gitlab")} />);
  fireEvent.click(button("Reconnect")!);
  expect(await screen.findByText(/This is 'bob@example.com'/)).toBeTruthy();
  backend.refusal = null;
  await waitFor(() => expect(button("Sign in")!.disabled).toBe(false));
  fireEvent.click(button("Sign in")!);
  await waitFor(() => expect(called("connectors_oauth_reconnect")).toHaveLength(2));
});

it("takes a new token, and for S3 a new access key", async () => {
  render(<AccountRow account={account("s3", { connection: { access_key: "OLD", bucket: "b" } })} />);
  fireEvent.click(button("Reconnect")!);
  const [accessKey, secretKey] = Array.from(document.querySelectorAll("input"));
  expect(accessKey.value).toBe("OLD");
  expect(secretKey.type).toBe("password");
  fireEvent.change(accessKey, { target: { value: "NEW" } });
  fireEvent.change(secretKey, { target: { value: "secret" } });
  fireEvent.click(button("Verify & save")!);
  await waitFor(() => expect(called("connectors_replace_token")).toHaveLength(1));
  expect(called("connectors_replace_token")[0]).toEqual({ id: "id-1", token: "secret", accessKey: "NEW" });

  cleanup();
  render(<AccountRow account={account("slack")} />);
  fireEvent.click(button("Reconnect")!);
  expect(document.querySelectorAll("input")).toHaveLength(1);
});

it("offers it only where the app does the signing in", () => {
  for (const provider of ["github", "extension"] as const) {
    render(<AccountRow account={account(provider, { last_error: "expired" })} />);
    expect(button("Reconnect")).toBeNull();
    cleanup();
  }
});

it("asks for nothing but a name when an app is saved, and links to the provider when not", async () => {
  const info = OAUTH_PROVIDERS.find((one) => one.provider === "google_calendar")!;
  render(<OAuthConnectForm info={info} onDone={() => {}} />);
  await screen.findByText("Uses the app you already registered.");
  expect(document.querySelectorAll("input")).toHaveLength(1);
  expect(screen.queryByText("http://127.0.0.1:50000/")).toBeNull();
  fireEvent.click(button("Use another app")!);
  expect(document.querySelectorAll("input")).toHaveLength(3);

  cleanup();
  backend.registered = false;
  render(<OAuthConnectForm info={info} onDone={() => {}} />);
  await screen.findByText("http://127.0.0.1:50000/");
  fireEvent.click(button("Register an app at Google Calendar")!);
  expect(vi.mocked(openUrl)).toHaveBeenCalledWith("https://console.cloud.google.com/apis/credentials");
});

it("points to it when the sign-in has ended, not when the service is down", () => {
  const isPointedTo = (last_error: string) => {
    render(<AccountRow account={account("gitlab", { last_error })} />);
    const strong = button("Reconnect")!.className;
    cleanup();
    return strong;
  };
  const ended = isPointedTo("gitlab authorization was revoked or expired — choose Reconnect in Settings → Connectors (x).");
  const old = isPointedTo("gitlab authorization was revoked or expired — remove it and connect it again in Settings → Connectors (x).");
  const down = isPointedTo("gitlab answered HTTP 503");
  expect(old).toBe(ended);
  expect(down).not.toBe(ended);
});
