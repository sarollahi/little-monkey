// @vitest-environment jsdom
/**
 * What Studio's list of available tools says about a tool's version, and what
 * happens to the tool when its version changes.
 *
 * Which version a row is for is decided in Rust and tested there
 * (`src-tauri/src/studio_tools/versions/tests.rs`).
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";

import type { StudioTool, StudioToolOffer } from "../../lib/studioTools";
import { loadLocaleTranslations } from "../../lib/i18n";
import type { M3InstalledFileState } from "../../lib/runtimeHubClient";
import { useLocaleStore } from "../../store/localeStore";

const mocks = vi.hoisted(() => ({
  list: vi.fn(),
  running: vi.fn(),
  offers: vi.fn(),
  add: vi.fn(),
  remove: vi.fn(),
  manifest: vi.fn(),
  importCatalog: vi.fn(),
  syncCatalog: vi.fn(),
  install: vi.fn(),
  installed: vi.fn(),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(async () => "/picked/catalog.json") }));
vi.mock("./CreatorHubPanel", () => ({ CreatorHubPanel: () => null }));

vi.mock("../../lib/studioTools", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../lib/studioTools")>();
  return { ...original, toolsClient: { ...original.toolsClient, ...mocks } };
});

vi.mock("../../lib/runtimeHubClient", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../lib/runtimeHubClient")>();
  return {
    ...original,
    runtimeHubClient: {
      ...original.runtimeHubClient,
      componentSyncCatalog: mocks.syncCatalog,
      componentInstall: mocks.install,
      componentInstalled: mocks.installed,
    },
  };
});

const { ToolPanel } = await import("./ToolPanel");

const ID = "face-swap-ghost-3_256";
const OLD = "ghost-3_256-a057e881612ff4582c3d8d0655fbf5666c160b8e-linux-x86_64";
const NEW = "ghost-3_256-ee935f98d5ce7cb8d1cf3db09a08df92845b3ba5-linux-x86_64";

const offer = (
  state: StudioToolOffer["state"],
  publishedAtMs: number | null = null,
  publisher: string | null = null,
): StudioToolOffer => ({
  state,
  publishedAtMs,
  publisher,
  entry: {
    schemaVersion: 1,
    sourceId: "local",
    componentId: ID,
    kind: "studio_tool",
    displayName: "Face Swap (GHOST 3_256)",
    accelerator: null,
    version: NEW,
    channel: "pinned",
    downloadUrl: "https://github.com/sarollahi/little-monkey/releases/download/new/face-swap",
    sha256: "b".repeat(64),
    sizeBytes: 1_502_987_816,
    publishedAtMs: publishedAtMs ?? 1,
    compatibilityNote: null,
    metadata: {},
  },
});

const tool = (version: string): StudioTool => ({
  id: ID,
  name: "Face Swap (GHOST 3_256)",
  path: `/components/${version}`,
  version,
  managed: true,
});

/** What the Runtime Hub says about the file of `tool(version)`. */
const inHub = (version: string, fileState: M3InstalledFileState) => [
  {
    componentId: ID,
    versions: [
      {
        artifactPath: `/components/${version}`,
        fileState,
        reinstall: fileState === "ready" ? null : { ...offer("install").entry, version },
      },
    ],
  },
];

const button = (name: string) => screen.findByRole<HTMLButtonElement>("button", { name });

beforeEach(() => {
  for (const mock of Object.values(mocks)) mock.mockReset();
  mocks.list.mockResolvedValue([]);
  mocks.running.mockResolvedValue([]);
  mocks.installed.mockResolvedValue(inHub(NEW, "ready"));
  mocks.syncCatalog.mockResolvedValue([]);
  mocks.manifest.mockResolvedValue({ schemaVersion: 1, id: ID, name: "Face Swap", inputs: [] });
});

afterEach(() => {
  cleanup();
  useLocaleStore.setState({ locale: "en-US" });
});

describe("the list of available tools", () => {
  it("offers a tool that is not installed", async () => {
    mocks.offers.mockResolvedValue([offer("install")]);
    render(<ToolPanel railSlot={null} />);
    expect((await button("Install")).disabled).toBe(false);
    expect(screen.getByText("ghost-3_256-ee935f98 · 1.5 GB").title).toBe(NEW);
  });

  it("does not offer the version that is installed", async () => {
    mocks.list.mockResolvedValue([tool(NEW)]);
    mocks.offers.mockResolvedValue([offer("installed")]);
    render(<ToolPanel railSlot={null} />);
    expect((await button("Installed")).disabled).toBe(true);
  });

  it("shows the day of a version that has one, and the publisher where two offer the tool", async () => {
    const day = Date.UTC(2027, 0, 15, 12);
    mocks.offers.mockResolvedValue([offer("install", day, "tools.example")]);
    render(<ToolPanel railSlot={null} />);
    const shown = new Intl.DateTimeFormat(undefined, { dateStyle: "medium" }).format(day);
    await screen.findByText(`ghost-3_256-ee935f98 · ${shown} · 1.5 GB · tools.example`);
  });

  it("is not stopped by a catalog whose date is none", async () => {
    mocks.offers.mockResolvedValue([offer("install", Number.MAX_SAFE_INTEGER)]);
    render(<ToolPanel railSlot={null} />);
    await screen.findByText("ghost-3_256-ee935f98 · 1.5 GB");
  });

  it("still lists what it knows when the catalog cannot be fetched", async () => {
    mocks.syncCatalog.mockRejectedValue(new Error("offline"));
    mocks.offers.mockResolvedValue([offer("install")]);
    render(<ToolPanel railSlot={null} />);
    await button("Install");
  });

  it("looks again after a catalog was imported and after a tool was removed", async () => {
    mocks.list.mockResolvedValue([tool(NEW)]);
    mocks.offers.mockResolvedValueOnce([]).mockResolvedValueOnce([offer("installed")]);
    mocks.offers.mockResolvedValue([offer("install")]);
    mocks.remove.mockResolvedValue([]);
    render(<ToolPanel railSlot={null} />);
    await screen.findByText("No tools are published for this app version yet.");

    fireEvent.click(await button("Import a catalog"));
    await button("Installed");
    expect(mocks.importCatalog).toHaveBeenCalledWith("/picked/catalog.json");

    fireEvent.click(await button("Remove this tool"));
    await button("Install");
  });
});

describe("updating a tool", () => {
  it("installs the new version and starts the selected tool again", async () => {
    mocks.list.mockResolvedValue([tool(OLD)]);
    mocks.offers.mockResolvedValueOnce([offer("update")]);
    mocks.offers.mockResolvedValue([offer("installed")]);
    let downloaded = (_: unknown) => {};
    mocks.install.mockReturnValue(new Promise((resolve) => (downloaded = resolve)));
    mocks.add.mockResolvedValue([tool(NEW)]);
    render(<ToolPanel railSlot={null} />);

    // The old version is in use, as it is for somebody who finds the update.
    fireEvent.click(await screen.findByText("Version ghost-3_256-a057e881"));
    await waitFor(() => expect(mocks.manifest).toHaveBeenCalledTimes(1));

    fireEvent.click(await button("Update"));
    expect((await button("Updating…")).disabled).toBe(true);
    expect(mocks.add).not.toHaveBeenCalled();
    downloaded({
      componentId: ID,
      displayName: "Face Swap (GHOST 3_256)",
      activeVersionKey: "new",
      versions: [
        { versionKey: "old", version: OLD, artifactPath: `/components/${OLD}` },
        { versionKey: "new", version: NEW, artifactPath: `/components/${NEW}` },
      ],
    });

    await button("Installed");
    expect(mocks.install.mock.calls[0][0].request.entry.version).toBe(NEW);
    expect(mocks.add).toHaveBeenCalledWith(tool(NEW));
    await screen.findByText("Version ghost-3_256-ee935f98");
    // What it declares may have changed, and the old process is gone.
    await waitFor(() => expect(mocks.manifest).toHaveBeenCalledTimes(2));
  });

  it("keeps offering the update when it fails", async () => {
    mocks.list.mockResolvedValue([tool(OLD)]);
    mocks.offers.mockResolvedValue([offer("update")]);
    mocks.install.mockRejectedValue("the download stopped");
    render(<ToolPanel railSlot={null} />);
    fireEvent.click(await button("Update"));
    await screen.findByText(/the download stopped/);
    expect((await button("Update")).disabled).toBe(false);
    expect(mocks.add).not.toHaveBeenCalled();
  });
});

describe("a tool whose file is missing or damaged", () => {
  it("says so, and installs the same version again", async () => {
    mocks.list.mockResolvedValue([tool(OLD)]);
    mocks.installed.mockResolvedValueOnce(inHub(OLD, "missing"));
    mocks.installed.mockResolvedValue(inHub(OLD, "ready"));
    // Without a catalog, and so without an offer for it.
    mocks.offers.mockResolvedValue([]);
    mocks.install.mockResolvedValue({
      componentId: ID,
      displayName: "Face Swap (GHOST 3_256)",
      activeVersionKey: "old",
      versions: [{ versionKey: "old", version: OLD, artifactPath: `/components/${OLD}` }],
    });
    mocks.add.mockResolvedValue([tool(OLD)]);
    render(<ToolPanel railSlot={null} />);

    await screen.findByText("File missing");
    await screen.findByText(/The file of this tool is gone, so it cannot start/);
    expect(screen.queryByText("Verified")).toBeNull();

    fireEvent.click(await button("Install again"));
    await screen.findByText("Verified");
    expect(mocks.install.mock.calls[0][0].request.entry.version).toBe(OLD);
    expect(screen.queryByText("File missing")).toBeNull();
    await waitFor(() => expect(mocks.manifest).toHaveBeenCalledTimes(1));
  });

  it("is removed like any other, and can be installed from the list then", async () => {
    mocks.list.mockResolvedValue([tool(NEW)]);
    mocks.installed.mockResolvedValueOnce(inHub(NEW, "damaged")).mockResolvedValue([]);
    mocks.offers.mockResolvedValueOnce([]).mockResolvedValue([offer("install")]);
    mocks.remove.mockResolvedValue([]);
    render(<ToolPanel railSlot={null} />);
    await screen.findByText("File damaged");
    fireEvent.click(await button("Remove this tool"));
    await button("Install");
    expect(mocks.remove).toHaveBeenCalledWith(ID);
  });

  it("is offered again in the list of available tools", async () => {
    mocks.offers.mockResolvedValue([offer("reinstall")]);
    render(<ToolPanel railSlot={null} />);
    expect((await button("Install again")).disabled).toBe(false);
  });

  it("keeps saying so when installing it again fails", async () => {
    mocks.list.mockResolvedValue([tool(NEW)]);
    mocks.installed.mockResolvedValue(inHub(NEW, "missing"));
    mocks.offers.mockResolvedValue([]);
    mocks.install.mockRejectedValue("the download stopped");
    render(<ToolPanel railSlot={null} />);
    fireEvent.click(await button("Install again"));
    await screen.findByText(/the download stopped/);
    screen.getByText("File missing");
    expect((await button("Install again")).disabled).toBe(false);
  });

  // The whole file is only read before a start, so that is where damage that
  // leaves the size alone is found.
  it("says what the start found out, in the language of the app", async () => {
    await loadLocaleTranslations("de-DE");
    useLocaleStore.setState({ locale: "de-DE" });
    mocks.list.mockResolvedValue([tool(NEW)]);
    mocks.installed.mockResolvedValueOnce(inHub(NEW, "ready"));
    mocks.installed.mockResolvedValue(inHub(NEW, "damaged"));
    mocks.offers.mockResolvedValueOnce([offer("installed")]);
    mocks.offers.mockResolvedValue([offer("reinstall")]);
    mocks.manifest.mockRejectedValue("The file of Face Swap is damaged. Install it again or remove it.");
    render(<ToolPanel railSlot={null} />);
    const row = (await screen.findByText("Verifiziert")).closest("button");
    fireEvent.click(row!);
    await screen.findByText("Datei beschädigt");
    await waitFor(() =>
      expect(screen.getAllByRole("button", { name: "Neu installieren" })).toHaveLength(2),
    );
    expect(screen.queryByText(/is damaged/)).toBeNull();
  });
});

describe("a tool that has no room to unpack", () => {
  // The path of Windows, where "AppData" reads like a cause of its own.
  const folder = "C:\\Users\\a\\AppData\\Local\\Temp";
  const noRoom = { noRoom: { tool: "Face Swap", folder, freeBytes: 1_100_000_000 } };

  const start = async () => {
    mocks.list.mockResolvedValue([tool(NEW)]);
    mocks.offers.mockResolvedValue([]);
    render(<ToolPanel railSlot={null} />);
    fireEvent.click(await screen.findByText("Face Swap (GHOST 3_256)"));
  };

  it("says so, and where, and starts when it is clicked again", async () => {
    mocks.manifest.mockRejectedValueOnce(noRoom);
    await start();
    const message = await screen.findByText(/there is not enough space in/);
    expect(message.textContent).toContain(folder);
    expect(message.textContent).toContain("only 1.1 GB was free");

    fireEvent.click(screen.getByText("Face Swap (GHOST 3_256)"));
    await waitFor(() => expect(mocks.manifest).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.queryByText(/there is not enough space in/)).toBeNull());

    // It runs now, so another click leaves it alone.
    fireEvent.click(screen.getByText("Face Swap (GHOST 3_256)"));
    expect(mocks.manifest).toHaveBeenCalledTimes(2);
  });

  it.each(["de-DE", "es-419", "es-ES", "fr-FR", "hi-IN", "id-ID", "it-IT", "ja-JP", "ko-KR", "pt-BR"] as const)(
    "says it in %s, without an English sentence behind it",
    async (locale) => {
      await loadLocaleTranslations(locale);
      useLocaleStore.setState({ locale });
      mocks.manifest.mockRejectedValue(noRoom);
      await start();
      const message = (await screen.findByText((text) => text.includes(folder))).textContent ?? "";
      expect(message).toContain("Face Swap");
      expect(message).toContain("1.1 GB");
      expect(message).not.toMatch(/\{|enough space|\($/);
    },
  );

  it("shows any other failure as it was", async () => {
    mocks.manifest.mockRejectedValue("The tool exited early (exit status: 1)");
    await start();
    await screen.findByText("The tool exited early (exit status: 1)");
  });
});
