import { usePromptStore } from "../store/promptStore";
import { useNativeSkillsStore } from "../store/nativeSkillsStore";
import {
  ecosystemClient,
  type ActivePluginRuntimeSnapshot,
  type ActiveSkillDescriptor,
  type PluginRuntimeDescriptor,
} from "./ecosystemClient";
import {
  localPromptSkills,
  nativeSkills,
  packageAssistantSkills,
  packageRuleInvocations,
  packageSkills,
  parseSkillTurn,
  type SkillInvocationSnapshot,
  type SlashSkill,
} from "./skills";

export interface TurnInstructions {
  invocations: SkillInvocationSnapshot[];
  availableSkills: SlashSkill[];
  pluginSnapshots: ActivePluginRuntimeSnapshot[];
  runtimes: PluginRuntimeDescriptor[];
}

/**
 * Works out which skills and plugin rules go with a message, right before it is
 * sent. Rejects when plugin instructions cannot be verified; the message must
 * not be sent then.
 */
export async function prepareTurnInstructions(
  text: string,
  knownPackageSkills?: ActiveSkillDescriptor[],
): Promise<TurnInstructions> {
  const pluginSnapshots = await ecosystemClient.activePluginSnapshots();
  const runtimes = pluginSnapshots.some((snapshot) => snapshot.manifest.kind === "assistant")
    ? await ecosystemClient.pluginRuntime()
    : [];
  const readyAssistantIds = new Set(
    runtimes.filter((runtime) => runtime.health === "healthy").map((runtime) => runtime.package_id),
  );
  const activePackageSkills = knownPackageSkills ?? await ecosystemClient.activeSkills();
  let native: ReturnType<typeof useNativeSkillsStore.getState>["descriptors"] = [];
  try {
    await useNativeSkillsStore.getState().refresh();
    native = useNativeSkillsStore.getState().descriptors;
  } catch {
    // Never reuse a stale external snapshot after discovery fails.
  }
  const availableSkills = [
    ...localPromptSkills(usePromptStore.getState().entries),
    ...nativeSkills(native),
    ...packageSkills(activePackageSkills),
    ...packageAssistantSkills(pluginSnapshots, readyAssistantIds),
  ];
  const parsed = parseSkillTurn(text, availableSkills);
  return {
    invocations: [
      ...packageRuleInvocations(pluginSnapshots, parsed?.request ?? text.trim()),
      ...(parsed?.invocations ?? []),
    ],
    availableSkills,
    pluginSnapshots,
    runtimes,
  };
}
