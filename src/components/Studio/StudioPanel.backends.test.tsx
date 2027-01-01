// @vitest-environment jsdom
/** What Studio says about each image service: its address and how many models it offers. */
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";

import type { RemoteBackend } from "../../lib/studioClient";

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ onCloseRequested: vi.fn(async () => vi.fn()) }),
}));

const service = (id: string, models: string[]): RemoteBackend => ({
  id,
  label: id,
  kind: "open_ai_compatible",
  baseUrl: `https://${id}.example.com/v1`,
  providerId: null,
  workflowTemplate: null,
  supportsEditing: false,
  models,
});

vi.mock("../../lib/studioClient", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/studioClient")>()),
  studioClient: {
    engineStatus: async () => ({
      supported: true,
      engineInstalled: true,
      mfluxSupported: false,
      mfluxInstalled: false,
      loadedModelId: null,
      totalRamBytes: 32_000_000_000,
    }),
    models: async () => [],
    gallery: async () => [],
    loras: async () => [],
    parts: async () => [],
    backends: async () => [service("single", ["gpt-image-1"]), service("several", ["a", "b", "c"])],
    capabilities: async () => null,
    licenseRegion: async () => null,
    onProgress: async () => () => {},
  },
}));

// Read once, when the module is imported, to decide whether this is the desktop window.
(window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
const { StudioPanel } = await import("./StudioPanel");

describe("StudioPanel image services", () => {
  afterEach(cleanup);

  it("says one model in the singular and more in the plural", async () => {
    // jsdom ships `<dialog>` without its methods; the lightbox effect calls them on every render.
    HTMLDialogElement.prototype.showModal = vi.fn();
    HTMLDialogElement.prototype.close = vi.fn();
    render(<StudioPanel mode="models" railSlot={null} />);
    expect((await screen.findByText(/single\.example\.com/)).textContent).toMatch(/ · 1 model$/);
    expect(screen.getByText(/several\.example\.com/).textContent).toMatch(/ · 3 models$/);
  });
});
