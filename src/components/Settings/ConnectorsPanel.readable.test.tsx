// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";

const account = (id: string, provider: string) => ({
  id, provider, label: id, scopes: [], credential_ref: null, identity: null,
  created_at: 1, last_verified_at: 1, last_error: null, connection: null,
});
vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => true,
  invoke: async (command: string) => {
    if (command === "connectors_list") return [account("New", "notion"), account("Old", "google_drive"), account("Talk", "discord")];
    if (command === "connectors_readable") return { New: "yes", Old: "reconnect", Talk: "no" };
    return [];
  },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}) }));

import { AccountRow } from "./ConnectorsPanel";
import { useConnectorsStore } from "../../store/connectorsStore";

afterEach(cleanup);

it("says which accounts chats can read and which have to be connected again", async () => {
  await useConnectorsStore.getState().refresh();
  const said = useConnectorsStore.getState().accounts.map((one) => {
    cleanup();
    render(<AccountRow account={one} />);
    return [
      screen.queryByText("Chats and Knowledge can read this account.") !== null,
      screen.queryByText(/Reconnect it to let chats/) !== null,
    ];
  });
  expect(said).toEqual([[true, false], [false, true], [false, false]]);
});
