// @vitest-environment jsdom
/**
 * A component whose file is missing or damaged: what its card says, and the two
 * ways out of it.
 *
 * Which state a file is in is decided in Rust and tested there
 * (`src-tauri/tests/m3_component_hub_contract.rs`).
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invoke(...args),
}));

import type {
  M3ComponentCatalogEntry,
  M3InstalledComponent,
  M3InstalledComponentVersion,
  M3InstalledFileState,
} from "../../../lib/runtimeHubClient";
import { RuntimeHubComponents } from "./RuntimeHubComponents";
import { useRuntimeHubStore } from "../../../store/runtimeHubStore";

function entry(componentId: string, version: string): M3ComponentCatalogEntry {
  return {
    schemaVersion: 1,
    sourceId: "local",
    componentId,
    kind: "studio_tool",
    displayName: componentId,
    accelerator: null,
    version,
    channel: "stable",
    downloadUrl: `https://components.example.test/${version}`,
    sha256: "a".repeat(64),
    sizeBytes: 1024,
    publishedAtMs: 1_000,
    compatibilityNote: null,
    metadata: {},
  };
}

function component(
  componentId: string,
  ...versions: [version: string, fileState: M3InstalledFileState][]
): M3InstalledComponent {
  return {
    componentId,
    kind: "studio_tool",
    displayName: componentId,
    accelerator: null,
    channel: "stable",
    activeVersionKey: versions[0][0],
    versions: versions.map(([version, fileState], index): M3InstalledComponentVersion => ({
      versionKey: version,
      version,
      channel: "stable",
      sha256: "a".repeat(64),
      sizeBytes: 1024,
      sourceUrl: `https://components.example.test/${version}`,
      artifactPath: `/components/${version}`,
      fileState,
      reinstall: fileState === "ready" ? null : entry(componentId, version),
      installedAtMs: 1_000 - index,
      publishedAtMs: 1_000,
      active: index === 0,
      compatibilityNote: null,
    })),
  };
}

let installed: M3InstalledComponent[];

beforeEach(() => {
  invoke.mockReset();
  invoke.mockImplementation(async (command: string) =>
    command === "m3_component_installed" ? installed : [],
  );
});

afterEach(() => {
  cleanup();
});

function show(...components: M3InstalledComponent[]) {
  installed = components;
  useRuntimeHubStore.setState({
    installedComponents: components,
    componentRegistry: [],
    componentUpdateChecks: [],
    busy: {},
    errors: {},
  });
  render(<RuntimeHubComponents />);
}

const card = (name: string) =>
  within(screen.getByRole("heading", { name }).closest("article") as HTMLElement);

const requests = (command: string) =>
  invoke.mock.calls.filter(([name]) => name === command).map(([, args]) => args.request);

describe("a component whose file is missing or damaged", () => {
  it("is the only one that says so", () => {
    show(component("good", ["1", "ready"]), component("bad", ["2", "missing"]));
    expect(card("good").getByText("Verified")).toBeTruthy();
    expect(card("good").queryByText("File missing")).toBeNull();
    expect(card("good").queryByRole("button", { name: "Remove" })).toBeNull();
    expect(card("bad").queryByText("Verified")).toBeNull();
    expect(card("bad").getAllByText("File missing")).toHaveLength(2);
    expect(card("bad").getByText(/The downloaded file of this version is gone/)).toBeTruthy();
  });

  it("is installed again from what the hub recorded, without a catalog", async () => {
    show(component("bad", ["2", "damaged"]));
    installed = [component("bad", ["2", "ready"])];
    fireEvent.click(card("bad").getByRole("button", { name: "Install again" }));
    await waitFor(() => expect(card("bad").getByText("Verified")).toBeTruthy());
    expect(requests("m3_component_install")).toEqual([{ entry: entry("bad", "2") }]);
  });

  it("is removed, and the others stay", async () => {
    show(component("good", ["1", "ready"]), component("bad", ["2", "missing"]));
    installed = [component("good", ["1", "ready"])];
    fireEvent.click(card("bad").getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(screen.queryByRole("heading", { name: "bad" })).toBeNull());
    expect(requests("m3_component_remove_version")).toEqual([{ componentId: "bad", versionKey: "2" }]);
    expect(card("good").getByText("Verified")).toBeTruthy();
  });

  it("is no version to go back to", () => {
    show(component("tool", ["3", "ready"], ["2", "missing"], ["1", "ready"]));
    expect(card("tool").getByText("Verified")).toBeTruthy();
    expect(card("tool").getAllByText("File missing")).toHaveLength(1);
    expect(card("tool").getAllByRole("button", { name: "Roll back to this version" })).toHaveLength(1);
  });

  it("shows why it could not be removed", async () => {
    show(component("bad", ["2", "missing"]));
    invoke.mockImplementation(async (command: string) => {
      if (command === "m3_component_remove_version") throw "the disk is read-only";
      return command === "m3_component_installed" ? installed : [];
    });
    fireEvent.click(card("bad").getByRole("button", { name: "Remove" }));
    expect(await card("bad").findByText("the disk is read-only")).toBeTruthy();
    expect(card("bad").getAllByText("File missing")).toHaveLength(2);
  });
});
