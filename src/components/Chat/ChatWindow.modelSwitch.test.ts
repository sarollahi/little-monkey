import { beforeEach, describe, expect, it } from "vitest";

import { useModelStore } from "../../store/modelStore";
import { useSessionStore } from "../../store/sessionStore";
import { useSettingsStore } from "../../store/settingsStore";
import { ownModelOf } from "../../lib/sessionModel";
import { switchModelFromSlash } from "./ChatWindow";

const chat = (id: string) => ({
  id, title: "", messages: [], createdAt: 0, updatedAt: 0, pinned: false, unread: false, archived: false, groupId: null, modelTarget: null,
  comparisonBranch: null, workspacePath: null, personaId: null, attachedStackIds: [], docChatMode: false, subagentRuns: {},
});

const provider = {
  id: "openrouter",
  label: "OpenRouter",
  base_url: "https://openrouter.ai/api/v1",
  is_custom: false,
  has_key: true, is_extension: false
};

describe("/model provider curation", () => {
  beforeEach(() => {
    useSessionStore.setState({ sessions: [chat("chat"), chat("other")], activeSessionId: "chat" });
    useModelStore.setState({
      installed: [],
      ollamaModels: [],
      providers: [provider],
      providerModels: {
        openrouter: [{ id: "model-a" }, { id: "model-b" }],
      },
      activeProvider: "local",
      activeProviderId: null,
      activeProviderModel: null,
    });
    useSettingsStore.setState({
      providerModelFilters: {
        openrouter: {
          showAll: false,
          selectedModelIds: ["model-a"],
        },
      },
    });
  });

  it("rejects an unselected provider model", async () => {
    await expect(
      switchModelFromSlash("chat", "openrouter:model-b"),
    ).rejects.toThrow(/No configured model matches/);
  });

  it("changes this chat and nothing else", async () => {
    useModelStore.setState({ activeProvider: "ollama", activeOllamaModel: "llama3", ollamaModels: [{ name: "llama3" }] as never });
    await switchModelFromSlash("chat", "openrouter:model-a");
    expect(ownModelOf("chat")).toMatchObject({ providerId: "openrouter", model: "model-a" });
    expect(ownModelOf("other")).toBeNull();
    expect(useModelStore.getState()).toMatchObject({ activeProvider: "ollama", activeOllamaModel: "llama3" });

    await expect(switchModelFromSlash("chat", "default")).resolves.toContain("llama3");
    expect(ownModelOf("chat")).toBeNull();
  });

  it("selects the app's model too while there is none", async () => {
    await expect(
      switchModelFromSlash("chat", "openrouter:model-a"),
    ).resolves.toBe("openrouter:model-a");

    expect(useModelStore.getState()).toMatchObject({
      activeProvider: "provider",
      activeProviderId: "openrouter",
      activeProviderModel: "model-a",
    });
  });

  it("keeps the active model addressable after it is unchecked", async () => {
    useModelStore.setState({
      activeProvider: "provider",
      activeProviderId: "openrouter",
      activeProviderModel: "model-b",
    });

    await expect(
      switchModelFromSlash("chat", "openrouter:model-b"),
    ).resolves.toBe("openrouter:model-b");
  });
});
