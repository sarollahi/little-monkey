/** Which chat a model picker is for. Inside none, it picks the app's model. */
import { createContext, useContext } from "react";

import { useModelStore } from "../store/modelStore";
import { appModelKey, chooseModel, useOwnModel, type ModelChoice } from "./sessionModel";

export const ModelScope = createContext<string | null>(null);

export function useModelChoice(): {
  inChat: boolean;
  /** The key of the model in use. */
  current: string | null;
  choose: (choice: ModelChoice) => Promise<void>;
} {
  const sessionId = useContext(ModelScope);
  const own = useOwnModel(sessionId);
  const ofApp = useModelStore(appModelKey);
  return { inChat: sessionId !== null, current: own?.key ?? ofApp, choose: (choice) => chooseModel(sessionId, choice) };
}
