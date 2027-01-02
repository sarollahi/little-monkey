/** The choice of each chat, with the real stores and a small stand-in for the
 * part of the app that runs local models. */
import { beforeEach, describe, expect, it, vi } from "vitest";

/** What `llama.rs` has loaded: a port for each path. */
const llama = vi.hoisted(() => ({ loaded: new Map<string, number>(), asked: [] as string[], held: [] as string[], refuse: null as string | null, next: 9000 }));
vi.mock("@tauri-apps/api/core", () => ({
  isTauri: () => true,
  invoke: async (command: string, args: Record<string, unknown> = {}) => {
    const path = args.modelPath as string;
    llama.asked.push(command);
    if (command === "llama_serving") return llama.loaded.get(path) ?? null;
    if (command === "llama_serve") {
      if (llama.refuse) throw llama.refuse;
      if (!llama.loaded.has(path)) llama.loaded.set(path, ++llama.next);
      return { port: llama.loaded.get(path), ctx_size: 8192, vision_enabled: false };
    }
    if (command === "local_models_hold") llama.held = args.paths as string[];
    if (command === "models_list_installed") return useModelStore.getState().installed;
    return null;
  },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

import { useModelStore, type ModelInfo } from "../store/modelStore";
import { useSessionStore, type ChatSession } from "../store/sessionStore";
import { holdLocalModel, holdUntil, localModelOf, releaseLocalModel, withLocalModel } from "./localHold";
import {
  appModelKey, chatContextWindow, chatEffort, chatModelKey, chooseEffort, chooseModel, followApp, isAppChoice, localModelState,
  makeAppModel, modelProblem, ownModelOf, type ModelChoice,
} from "./sessionModel";
import { chatModelSwitch, resolveTarget } from "./targetRouting";

const local = (id: string) => ({
  id, name: id, path: `/models/${id}.gguf`, kind: "chat", installed: true, size_gb: 1, tool_calling: true, is_external: false, repo: "", file: `${id}.gguf`,
}) as unknown as ModelInfo;
const gpt: ModelChoice = { kind: "provider", providerId: "openai", model: "gpt" };
const mini: ModelChoice = { kind: "provider", providerId: "openai", model: "mini" };
const llama3: ModelChoice = { kind: "ollama", model: "llama3" };
const qwen: ModelChoice = { kind: "local", model: local("qwen") };
const phi: ModelChoice = { kind: "local", model: local("phi") };

const chat = (id: string): ChatSession => ({
  id, title: "", messages: [], createdAt: 0, updatedAt: 0, pinned: false, unread: false, archived: false, groupId: null, modelTarget: null,
  comparisonBranch: null, workspacePath: null, personaId: null, attachedStackIds: [], docChatMode: false, subagentRuns: {},
});

const selection = () => {
  const { activeProvider, active, activeOllamaModel, activeProviderId, activeProviderModel, effortByTarget, llamaStatus } = useModelStore.getState();
  return { activeProvider, active, activeOllamaModel, activeProviderId, activeProviderModel, effortByTarget, llamaStatus };
};

beforeEach(() => {
  llama.loaded.clear();
  Object.assign(llama, { asked: [], held: [], refuse: null });
  useModelStore.setState({
    installed: [local("qwen"), local("phi")], active: null, llamaStatus: "stopped", llamaError: null, servedLocal: {}, mlxChat: null,
    ollamaModels: [{ name: "llama3", size_bytes: 1, is_cloud: false, tool_calling: true, vision: false, modified_at: "" }], ollamaReachable: true, activeOllamaModel: null,
    providers: [{ id: "openai", label: "OpenAI", base_url: "u", has_key: true, is_custom: false, is_extension: false }],
    providerModels: { openai: [{ id: "gpt" }, { id: "mini" }] }, effortByTarget: {},
    activeProvider: "provider", activeProviderId: "openai", activeProviderModel: "gpt",
    loadOllamaContextLimit: async () => undefined, refreshOllama: async () => undefined,
    refreshProviders: async () => undefined, refreshProviderModels: async () => undefined,
  } as never);
  useSessionStore.setState({ sessions: [chat("a"), chat("b")], activeSessionId: "a", messages: [], runningTurns: {} });
});

describe("the model of a chat", () => {
  it("is the app's until one is picked, and then moves neither the app nor another chat", async () => {
    expect(await resolveTarget("a")).toMatchObject({ kind: "provider", model: "gpt" });
    const before = selection();
    await chooseModel("a", llama3);
    await chooseModel("b", mini);
    expect(await resolveTarget("a")).toMatchObject({ kind: "ollama", model: "llama3" });
    expect(await resolveTarget("b")).toMatchObject({ kind: "provider", model: "mini" });
    expect(await resolveTarget()).toMatchObject({ kind: "provider", model: "gpt" });
    expect(selection()).toEqual(before);
  });

  it("follows the app again when asked to, and later changes of it", async () => {
    await chooseModel("a", mini);
    followApp("a");
    expect(chatModelKey("a")).toBe("provider:openai:gpt");
    useModelStore.getState().useOllamaModel("llama3");
    expect(chatModelKey("a")).toBe("ollama:llama3");
  });

  it("becomes the app's only when the user says so, with its effort", async () => {
    await chooseModel("a", mini);
    chooseEffort("a", "high");
    expect(isAppChoice(ownModelOf("a")!)).toBe(false);
    await makeAppModel("a");
    expect(isAppChoice(ownModelOf("a")!)).toBe(true);
    expect(chatModelKey("b")).toBe("provider:openai:mini");
    expect(chatEffort("b", { kind: "provider", providerId: "openai", model: "mini" })).toBe("high");
  });

  it("is the app's as well when nothing was selected there yet", async () => {
    useModelStore.setState({ activeProviderId: null, activeProviderModel: null });
    expect(appModelKey()).toBeNull();
    await chooseModel("a", mini);
    expect(appModelKey()).toBe("provider:openai:mini");
    await chooseModel("b", gpt);
    expect(appModelKey()).toBe("provider:openai:mini");
  });

  it("has an effort of its own", async () => {
    const target = { kind: "provider", providerId: "openai", model: "gpt" } as const;
    useModelStore.getState().setEffortForTarget("provider:openai:gpt", "low");
    expect(chatEffort("a", target)).toBe("low");
    chooseEffort("a", "high");
    expect([chatEffort("a", target), chatEffort("b", target)]).toEqual(["high", "low"]);
    chooseEffort("a", null);
    expect(chatEffort("a", target)).toBeUndefined();
    expect(useModelStore.getState().effortByTarget).toEqual({ "provider:openai:gpt": "low" });
  });

  it("stays when the chat is cleared or copied", async () => {
    await chooseModel("a", mini);
    useSessionStore.getState().addMessage("a", { role: "user", content: "Hi" });
    useSessionStore.getState().forkSession("a");
    expect(ownModelOf(useSessionStore.getState().activeSessionId)).toMatchObject({ model: "mini" });
    const cleared = useSessionStore.getState().clearSession("a")!;
    expect(ownModelOf(cleared)).toMatchObject({ model: "mini" });
  });
});

describe("a model that is gone", () => {
  it.each([
    ["the file was removed", qwen, { installed: [] }, "qwen"],
    ["the provider has no key", mini, { providers: [{ id: "openai", label: "OpenAI", has_key: false }] }, "OpenAI"],
    ["the provider does not offer it any more", mini, { providerModels: { openai: [{ id: "gpt" }] } }, "mini"],
    ["Ollama does not have it", llama3, { ollamaModels: [] }, "llama3"],
    ["Ollama is off", llama3, { ollamaModels: [], ollamaReachable: false }, "Ollama"],
  ])("is named, and no other one answers: %s", async (_, choice, change, named) => {
    await chooseModel("a", choice);
    useModelStore.setState(change as never);
    expect(modelProblem(ownModelOf("a")!, useModelStore.getState())).not.toBeNull();
    await expect(resolveTarget("a")).rejects.toThrow(named);
    // The choice stays, so that it works again once the model is back.
    expect(ownModelOf("a")).not.toBeNull();
    expect(await resolveTarget("b")).toMatchObject({ model: "gpt" });
  });
});

it("asks Ollama at the app's address, whatever address came with the chat", async () => {
  await chooseModel("a", llama3);
  const saved = { ...ownModelOf("a")!, baseUrl: "http://127.0.0.1:9999" } as never;
  useSessionStore.getState().setSessionModelTarget("a", saved);
  expect(await resolveTarget("a")).toEqual({ kind: "ollama", baseUrl: "http://127.0.0.1:11434", model: "llama3" });
});

describe("local models of chats", () => {
  const port = (target: unknown) => (target as { baseUrl: string }).baseUrl.split(":").pop();

  it("each answer their own chat, whatever is loaded already", async () => {
    useModelStore.setState({ activeProvider: "local", active: local("phi"), llamaStatus: "ready" });
    llama.loaded.set("/models/phi.gguf", 8090);
    await chooseModel("a", qwen);
    const [one, other] = await Promise.all([resolveTarget("a"), resolveTarget("a")]);
    expect(one).toMatchObject({ kind: "local", modelPath: "/models/qwen.gguf" });
    expect(port(one)).toBe(String(llama.loaded.get("/models/qwen.gguf")));
    expect(port(one)).not.toBe("8090");
    expect(other).toEqual(one);
    expect(useModelStore.getState().active?.id).toBe("phi");
    expect(llama.asked).not.toContain("llama_start");
    expect(llama.asked).not.toContain("llama_stop");
    expect(localModelState("/models/qwen.gguf").status).toBe("ready");
    expect(chatContextWindow("a")).toBe(8192);
  });

  it("say why they cannot run, instead of another one answering", async () => {
    useModelStore.setState({ activeProvider: "local", active: local("phi"), llamaStatus: "ready" });
    llama.loaded.set("/models/phi.gguf", 8090);
    llama.refuse = "There is not enough memory for this model next to the ones that are in use.";
    await expect(chooseModel("a", qwen)).rejects.toMatch("not enough memory");
    await expect(resolveTarget("a")).rejects.toThrow(/qwen[\s\S]*not enough memory/);
    expect(localModelState("/models/qwen.gguf")).toMatchObject({ status: "error", error: expect.stringContaining("not enough memory") });
    expect(useModelStore.getState().llamaStatus).toBe("ready");
  });

  it("are loaded again when a turn finds them unloaded", async () => {
    await chooseModel("a", qwen);
    const first = port(await resolveTarget("a"));
    llama.loaded.delete("/models/qwen.gguf");
    const second = port(await resolveTarget("a"));
    expect(second).not.toBe(first);
    expect(second).toBe(String(llama.loaded.get("/models/qwen.gguf")));
  });

  it("are kept for as long as work needs them", async () => {
    await chooseModel("a", qwen);
    expect([localModelOf("a"), localModelOf("b")]).toEqual(["/models/qwen.gguf", null]);
    await holdLocalModel("one", "/models/qwen.gguf");
    await holdLocalModel("two", "/models/phi.gguf");
    await holdLocalModel("three", "/models/qwen.gguf");
    expect(llama.held).toEqual(["/models/qwen.gguf", "/models/phi.gguf"]);
    releaseLocalModel("one");
    expect(llama.held).toEqual(["/models/phi.gguf", "/models/qwen.gguf"]);
    releaseLocalModel("two");
    releaseLocalModel("three");
    expect(llama.held).toEqual([]);

    await withLocalModel("/models/qwen.gguf", async () => expect(llama.held).toEqual(["/models/qwen.gguf"]));
    expect(llama.held).toEqual([]);
    const failed = holdUntil(Promise.reject(new Error("no")), "/models/phi.gguf");
    expect(llama.held).toEqual(["/models/phi.gguf"]);
    await expect(failed).rejects.toThrow("no");
    expect(llama.held).toEqual([]);
  });

  it("is chosen for two chats at the same time", async () => {
    await Promise.all([chooseModel("a", qwen), chooseModel("b", phi)]);
    const [a, b] = await Promise.all([resolveTarget("a"), resolveTarget("b")]);
    expect([a, b]).toMatchObject([{ modelPath: "/models/qwen.gguf" }, { modelPath: "/models/phi.gguf" }]);
    expect(port(a)).not.toBe(port(b));
    expect(appModelKey()).toBe("provider:openai:gpt");
  });
});

describe("an automatic switch", () => {
  const ollama = { kind: "ollama", baseUrl: "http://127.0.0.1:11434", model: "llama3" } as const;

  it("stays with its chat", async () => {
    const before = selection();
    const keep = chatModelSwitch("a");
    keep(ollama);
    // A second one in the same turn, for example after a picture.
    keep({ kind: "provider", providerId: "openai", model: "mini" });
    expect(ownModelOf("a")).toMatchObject({ kind: "provider", model: "mini" });
    expect(ownModelOf("b")).toBeNull();
    expect(selection()).toEqual(before);
  });

  it("does not undo what the user picks while it answers", async () => {
    const keep = chatModelSwitch("a");
    await chooseModel("a", mini);
    keep(ollama);
    expect(ownModelOf("a")).toMatchObject({ model: "mini" });
  });
});
