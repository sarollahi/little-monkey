// @vitest-environment jsdom
/**
 * Render-level cover for the picker's dropdown behavior. The sibling
 * `ModelSwitcher.test.ts` holds the pure filtering predicate; what needs a DOM
 * is the part that regressed once already — which sections a query reaches,
 * and whether the keyboard can get back out of the search box.
 */
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../../lib/i18n", async (original) => ({
  ...(await original<typeof import("../../lib/i18n")>()),
  useT: () => ({ t: (key: string) => key, locale: "en-US" }),
}));
vi.mock("./AddModelDialog", () => ({
  AddModelDialog: () => <div data-testid="add-model-dialog" />,
}));

import { useModelStore } from "../../store/modelStore";
import { useSettingsStore } from "../../store/settingsStore";
import { useSessionStore } from "../../store/sessionStore";
import { ownModelOf } from "../../lib/sessionModel";
import { EffortSelector } from "./EffortSelector";
import { ModelSwitcher } from "./ModelSwitcher";

const localModel = {
  id: "qwen-local", name: "Qwen Local", repo: "r", file: "f", size_gb: 1,
  tool_calling: true, installed: true, path: "/models/qwen.gguf",
  is_external: false, kind: "chat" as const,
};

function seed(overrides: Record<string, unknown> = {}) {
  useModelStore.setState({
    installed: [localModel, { ...localModel, id: "embed", name: "Embed Model", kind: "embedding" as const }],
    active: null,
    llamaStatus: "stopped",
    start: useModelStore.getInitialState().start,
    activeProvider: "local",
    activeOllamaModel: null,
    activeProviderId: null,
    activeProviderModel: null,
    ollamaModels: [{ name: "llama3:8b", size_bytes: 1, is_cloud: false, tool_calling: true, vision: false, modified_at: "" }],
    providers: [
      { id: "anthropic", label: "Anthropic", base_url: "u", is_custom: false, has_key: true, is_extension: false },
      // No key, but authenticates inside its own sandbox — still selectable.
      { id: "ext", label: "ExtProvider", base_url: "", is_custom: false, has_key: false, is_extension: true },
      { id: "nokey", label: "NoKey", base_url: "u", is_custom: false, has_key: false, is_extension: false },
    ],
    providerModels: {
      anthropic: [{ id: "claude-sonnet-4-5" }],
      ext: [{ id: "ext-model-1" }],
      nokey: [{ id: "should-not-appear" }],
    },
    providerModelRetirements: {},
    ...overrides,
  } as never);
  useSettingsStore.setState({
    providerModelFilters: {
      anthropic: { showAll: true, selectedModelIds: [] },
      ext: { showAll: true, selectedModelIds: [] },
      nokey: { showAll: true, selectedModelIds: [] },
    },
  } as never);
}

const chat = (id: string) => ({
  id, title: "", messages: [], createdAt: 0, updatedAt: 0, pinned: false, unread: false, archived: false, groupId: null, modelTarget: null,
  comparisonBranch: null, workspacePath: null, personaId: null, attachedStackIds: [], docChatMode: false, subagentRuns: {},
});

const trigger = () => screen.getByRole("button", { expanded: false });
const searchBox = () => screen.queryByPlaceholderText("ComparePicker.searchPlaceholder");

describe("ModelSwitcher dropdown", () => {
  beforeEach(() => seed());
  afterEach(cleanup);

  it.each(["ready", "starting"])("reuses a %s local model when returning from another provider", (llamaStatus) => {
    const start = vi.fn();
    seed({ active: localModel, activeProvider: "ollama", activeOllamaModel: "llama3:8b", llamaStatus, start });
    render(<ModelSwitcher />);
    fireEvent.click(trigger());
    fireEvent.click(screen.getByText("Qwen Local"));
    expect(useModelStore.getState().activeProvider).toBe("local");
    expect(start).not.toHaveBeenCalled();
    expect(trigger().getAttribute("aria-busy")).toBe(String(llamaStatus === "starting"));
  });

  it("offers local chat models and never embedding-only ones", () => {
    render(<ModelSwitcher />);
    fireEvent.click(trigger());
    expect(screen.getByText("Qwen Local")).toBeTruthy();
    expect(screen.queryByText("Embed Model")).toBeNull();
  });

  it("offers extension providers, which own no key, and skips unconnected ones", () => {
    render(<ModelSwitcher />);
    fireEvent.click(trigger());
    expect(screen.getByText("ext-model-1")).toBeTruthy();
    expect(screen.queryByText("should-not-appear")).toBeNull();
  });

  it("narrows to one section by its label, not just by model name", () => {
    render(<ModelSwitcher />);
    fireEvent.click(trigger());
    fireEvent.change(searchBox()!, { target: { value: "ModelSwitcher.ollamaSectionLabel" } });
    expect(screen.getByText("llama3:8b")).toBeTruthy();
    expect(screen.queryByText("Qwen Local")).toBeNull();
    expect(screen.queryByText("claude-sonnet-4-5")).toBeNull();
  });

  it("says so when a query matches nothing", () => {
    render(<ModelSwitcher />);
    fireEvent.click(trigger());
    fireEvent.change(searchBox()!, { target: { value: "zzzz" } });
    expect(screen.getByText("ComparePicker.noResultsTitle")).toBeTruthy();
  });

  it("drops the search box when there is nothing to search", () => {
    seed({ installed: [], ollamaModels: [], providers: [], providerModels: {} });
    render(<ModelSwitcher />);
    fireEvent.click(trigger());
    expect(searchBox()).toBeNull();
    expect(screen.getByText("ModelSwitcher.addModelHint")).toBeTruthy();
  });

  it("closes on Escape and hands focus back to the pill", () => {
    render(<ModelSwitcher />);
    const pill = trigger();
    fireEvent.click(pill);
    expect(searchBox()).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(searchBox()).toBeNull();
    expect(document.activeElement).toBe(pill);
  });

  it("returns focus to the pill after a model is picked", () => {
    render(<ModelSwitcher />);
    const pill = trigger();
    fireEvent.click(pill);
    fireEvent.click(screen.getByText("claude-sonnet-4-5").closest("button")!);
    expect(document.activeElement).toBe(pill);
  });

  it("forgets the previous query when reopened", () => {
    render(<ModelSwitcher />);
    fireEvent.click(trigger());
    fireEvent.change(searchBox()!, { target: { value: "zzzz" } });
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.click(trigger());
    expect((searchBox() as HTMLInputElement).value).toBe("");
  });

  it("opens setup from the footer and closes the dropdown behind it", async () => {
    render(<ModelSwitcher />);
    fireEvent.click(trigger());
    fireEvent.click(screen.getByText("OllamaPanel.addModelLabel"));
    expect(await screen.findByTestId("add-model-dialog")).toBeTruthy();
    expect(searchBox()).toBeNull();
  });
});

describe("the picker of a chat", () => {
  const open = (sessionId = "a") => {
    cleanup();
    render(<ModelSwitcher sessionId={sessionId} />);
    fireEvent.click(trigger());
  };
  const rowOf = (name: string) => screen.getAllByText(name).map((element) => element.closest("button")!).find((button) => button.className.includes("w-full"))!;
  const ticked = (name: string) => rowOf(name).querySelector("svg") !== null;
  beforeEach(() => {
    seed({ activeProvider: "provider", activeProviderId: "anthropic", activeProviderModel: "claude-sonnet-4-5", effortByTarget: {}, servedLocal: {}, loadOllamaContextLimit: async () => undefined, ollamaReachable: true });
    useSessionStore.setState({ sessions: [chat("a"), chat("b")], activeSessionId: "a" });
  });
  afterEach(cleanup);

  it("gives the chat a model of its own, and takes it back", () => {
    open();
    expect(ticked("ModelSwitcher.appModel")).toBe(true);
    fireEvent.click(rowOf("llama3:8b"));
    expect(ownModelOf("a")).toMatchObject({ kind: "ollama", model: "llama3:8b" });
    expect(useModelStore.getState().activeProviderModel).toBe("claude-sonnet-4-5");
    expect(trigger().textContent).toContain("llama3:8b");

    // Another chat still shows the app's.
    open("b");
    expect(ticked("ModelSwitcher.appModel")).toBe(true);
    expect(ticked("llama3:8b")).toBe(false);

    open();
    expect(ticked("llama3:8b")).toBe(true);
    fireEvent.click(rowOf("ModelSwitcher.appModel"));
    expect(ownModelOf("a")).toBeNull();
  });

  it("makes the chat's model the app's only through its own line", () => {
    open();
    expect(screen.queryByText("ModelSwitcher.useForNewChats")).toBeNull();
    fireEvent.click(rowOf("llama3:8b"));
    open();
    fireEvent.click(screen.getByText("ModelSwitcher.useForNewChats"));
    expect(useModelStore.getState()).toMatchObject({ activeProvider: "ollama", activeOllamaModel: "llama3:8b" });
    open();
    expect(screen.queryByText("ModelSwitcher.useForNewChats")).toBeNull();
  });

  it("names a model that was removed, and offers the others", () => {
    open();
    fireEvent.click(rowOf("llama3:8b"));
    useModelStore.setState({ ollamaModels: [], ollamaVersion: "1" } as never);
    open();
    expect(screen.getByRole("alert").textContent).toBe("SessionModel.ollamaMissing");
    expect(screen.getByText("llama3:8b").closest("button")!.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(rowOf("ext-model-1"));
    open();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("says that the chat's own local model is loading, or why it could not", () => {
    useModelStore.setState({ serveLocal: async () => { throw new Error("no"); } } as never);
    open();
    fireEvent.click(rowOf("Qwen Local"));
    useModelStore.setState({ servedLocal: { "/models/qwen.gguf": { status: "starting", contextLimit: null, vision: false, error: null } } } as never);
    open();
    expect(screen.getByLabelText("ModelCard.statusStarting")).toBeTruthy();
    useModelStore.setState({ servedLocal: { "/models/qwen.gguf": { status: "error", contextLimit: null, vision: false, error: "not enough memory" } } } as never);
    open();
    expect(screen.getByRole("alert").textContent).toBe("SessionModel.notLoaded");
  });

  it("keeps the effort with the chat", () => {
    render(<EffortSelector sessionId="a" ultracodeActive={false} onUltracodeChange={() => {}} />);
    fireEvent.click(screen.getByRole("button"));
    fireEvent.change(screen.getByRole("slider"), { target: { value: "3" } });
    expect(ownModelOf("a")).toMatchObject({ model: "claude-sonnet-4-5", effort: "high" });
    expect(ownModelOf("b")).toBeNull();
    expect(useModelStore.getState().effortByTarget).toEqual({});
  });
});
