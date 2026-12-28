// @vitest-environment jsdom
/**
 * Panels that show a list out of a store open, and follow the list.
 *
 * Each of these once asked its store for a list that was built anew on every
 * call. React takes that for a change that never ends and gives up with "Maximum
 * update depth exceeded", so the panel could not be opened at all, not even
 * empty. `freshSelectors.test.ts` looks for new cases in the source.
 */
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  // Never answers, so what a test puts in a store stays there.
  invoke: vi.fn(() => new Promise(() => {})),
  isTauri: () => false,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
  emit: vi.fn(async () => {}),
}));

import type { EngineeringStandard } from "../lib/standards";
import type { DraftWorkflow } from "../lib/workflowRecorder";
import { useDebateStore } from "../store/debateStore";
import { useDeepResearchStore } from "../store/deepResearchStore";
import { useStandardsStore } from "../store/standardsStore";
import { useWorkflowDraftStore } from "../store/workflowDraftStore";
import { WorkflowLibrary } from "./Browser/WorkflowLibrary";
import { DebatePanel } from "./Debate/DebatePanel";
import { DeepResearchWorkspacePanel } from "./DeepResearchWorkspace/DeepResearchWorkspacePanel";
import { StandardsStudioPanelImpl } from "./Settings/StandardsStudioPanelImpl";

const draft = (id: string, name: string): DraftWorkflow => ({
  id,
  name,
  status: "draft",
  createdAt: 1,
  updatedAt: 1,
  reviewedAt: null,
  sourceRecordingId: `recording-${id}`,
  originUrl: "https://example.com/",
  inputs: [],
  steps: [],
});

const standard: EngineeringStandard = {
  standard_id: "std-1",
  version: 1,
  title: "Name tests after behaviour",
  body: "A test says what the user gets.",
  scope: "repository",
  scope_path: null,
  applicability: { globs: [], languages: [], frameworks: [], task_keywords: [] },
  severity: "recommended",
  status: "candidate",
  origin: "manual",
  confidence: 1,
  tags: [],
  evidence: [],
  conflicts_with: [],
  supersedes: null,
  created_at_ms: 1,
  approved_at_ms: null,
  last_verified_at_ms: null,
  content_sha256: "0",
  drift: "healthy",
  revision_history: [],
  pending_revision: null,
  checker_command_ids: [],
};

describe("a panel with a list from a store", () => {
  beforeEach(() => {
    // React reports the endless update here before it throws.
    vi.spyOn(console, "error").mockImplementation(() => {});
    useDebateStore.setState({ runs: {}, order: [], activeRunId: null });
    useDeepResearchStore.setState({ runs: {}, order: [], selectedRunId: null });
    useWorkflowDraftStore.setState({ drafts: [] });
    useStandardsStore.setState({ document: null, lastCheckerResults: {} });
  });
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("opens Debate empty and adds a new debate", () => {
    render(<DebatePanel onClose={() => {}} />);
    const history = screen.getByRole("navigation");
    expect(history.querySelectorAll("button")).toHaveLength(0);

    act(() => void useDebateStore.getState().create("debate-1", "Tabs or spaces?", []));
    expect(history.querySelectorAll("button")).toHaveLength(1);
    expect(history.textContent).toContain("Tabs or spaces?");
  });

  it("opens Deep Research empty and adds a new run", () => {
    render(<DeepResearchWorkspacePanel onClose={() => {}} />);
    expect(screen.queryByText("Why is the sky blue?")).toBeNull();

    act(() => {
      useDeepResearchStore.getState().create("Why is the sky blue?");
      useDeepResearchStore.getState().create("Why is grass green?");
    });
    expect(screen.getAllByText("Why is the sky blue?").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Why is grass green?").length).toBeGreaterThan(0);
  });

  it("opens the workflow library and leaves out archived workflows", () => {
    useWorkflowDraftStore.setState({ drafts: [draft("a", "Book a room"), draft("b", "Send the report")] });
    render(<WorkflowLibrary />);
    expect(screen.getAllByRole("heading").map((each) => each.textContent)).toEqual(["Book a room", "Send the report"]);

    act(() => useWorkflowDraftStore.getState().archiveDraft("a"));
    expect(screen.getAllByRole("heading").map((each) => each.textContent)).toEqual(["Send the report"]);
  });

  it("opens Standards Studio with a standard whose checks never ran, and shows their results", () => {
    render(<StandardsStudioPanelImpl />);
    // Opening the panel reads the document again, so it comes in afterwards.
    act(() => useStandardsStore.setState({ document: { schema_version: 1, workspace_id: "w", generated_at_ms: 1, standards: [standard] } }));
    expect(screen.getByText("Name tests after behaviour")).toBeTruthy();

    act(() =>
      useStandardsStore.setState({
        lastCheckerResults: {
          "std-1": [{ commandId: "unit", label: "Unit tests", kind: "test", code: 0, stdout: "", stderr: "", durationMs: 12, timedOut: false }],
        },
      }),
    );
    expect(screen.getByText("Unit tests")).toBeTruthy();
  });
});
