/**
 * "Keep the computer awake", in **Settings → Tasks**. English source of truth;
 * the other locales override these keys in their own files.
 */
export const keepAwakeLocale: Record<string, string> = {
  "KeepAwakeCard.title": "Keep this computer awake",
  "KeepAwakeCard.off": "Off",
  "KeepAwakeCard.whileWorking": "While working",
  "KeepAwakeCard.always": "Always",
  "KeepAwakeCard.offDescription":
    "The computer goes to sleep as usual, which pauses whatever an agent is doing.",
  "KeepAwakeCard.whileWorkingDescription":
    "Holds off sleep while a chat, task or workflow runs, then lets go. The display can still turn off.",
  "KeepAwakeCard.alwaysDescription":
    "Holds off sleep for as long as Little Monkey is open, so scheduled tasks start on time. The display can still turn off.",
  "KeepAwakeCard.active": "Keeping this computer awake now.",
  "KeepAwakeCard.failed": "Could not keep the computer awake: {{error}}",
};
