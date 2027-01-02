import { invoke } from "@tauri-apps/api/core";

/** See src-tauri/src/test_list.rs. */
export type TestTool =
  | "vitest"
  | "jest"
  | "node"
  | "cargo"
  | "pytest"
  | "go"
  | "playwright"
  | "cypress"
  | "gradle"
  | "swift"
  | "xcode";

export const TOOL_NAMES: Record<TestTool, string> = {
  vitest: "Vitest",
  jest: "Jest",
  node: "Node.js",
  cargo: "Cargo",
  pytest: "pytest",
  go: "Go",
  playwright: "Playwright",
  cypress: "Cypress",
  gradle: "Gradle",
  swift: "Swift",
  xcode: "Xcode",
};

export interface TestCase {
  id: string;
  /** From the outermost group to the test itself. */
  name: string[];
  line: number | null;
  /** No file says it. The tool made it known when it ran. */
  added?: boolean;
}

export interface TestFile {
  path: string;
  tests: TestCase[];
}

/** The tests that one tool runs from one folder. */
export interface TestGroup {
  id: string;
  tool: TestTool;
  folder: string;
  files: TestFile[];
}

export interface TestList {
  folder: string;
  groups: TestGroup[];
  /** There are more files than the list holds. */
  cut: boolean;
}

export type Outcome = "passed" | "failed" | "skipped" | "notRun";

export interface Failure {
  message: string;
  place: { path: string; line: number } | null;
}

export interface TestReport {
  outcome: Outcome;
  durationMs: number | null;
  failure: Failure | null;
}

export interface FileReport {
  path: string;
  /** The file itself does not work, so its tests could not run. */
  failure: Failure | null;
  tests: Record<string, TestReport>;
}

export type Ended =
  | "finished"
  | "stopped"
  | "timedOut"
  | "notInstalled"
  | "noProgram"
  | "noBrowser"
  | "onlyOnMac"
  | "failed";

export interface RunReport {
  group: TestGroup;
  files: FileReport[];
  ended: Ended;
  detail: string | null;
  durationMs: number;
}

/** A file to run, or some of its tests. */
export interface Chosen {
  path: string;
  tests?: string[];
}

export const testList = {
  find: () => invoke<TestList>("test_list_find"),
  run: (runId: string, group: string, chosen: Chosen[] | null) =>
    invoke<RunReport>("test_list_run", { runId, group, chosen }),
  stop: (runId: string) => invoke<void>("tools_cancel_running", { turnId: runId }),
};
