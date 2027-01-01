// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { M3RuntimeCapability } from "../../../lib/runtimeHubClient";
import { useRuntimeHubStore } from "../../../store/runtimeHubStore";
import { RuntimeHubRuntimes } from "./RuntimeHubRuntimes";

const runtime = {
  descriptor: { runtimeId: "llama_cpp", kind: "llama_cpp", label: "llama.cpp", managed: true, apiBackend: "llama_cpp" },
  canLoad: true,
  canUnload: true,
  canLogs: false,
  canMetrics: false,
  canInfer: true,
  canEmbed: false,
  settings: [],
} as unknown as M3RuntimeCapability;

describe("the number of models a runtime has", () => {
  afterEach(cleanup);

  it.each([[0, "0 models"], [1, "1 model"], [2, "2 models"]])("is said for %i", (count, text) => {
    const models = Array.from({ length: count }, (_, index) => ({ id: `model-${index}` }));
    useRuntimeHubStore.setState({
      runtimes: [runtime],
      installedModels: [],
      runtimeDetails: { llama_cpp: { inventory: { models } } } as never,
      busy: {},
      errors: {},
      refreshRuntime: vi.fn().mockResolvedValue(undefined),
    });
    render(<RuntimeHubRuntimes />);
    expect(screen.getByText("Inventory").nextElementSibling?.textContent).toBe(text);
  });
});
