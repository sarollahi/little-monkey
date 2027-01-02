import { create } from "zustand";

import { errorMessage } from "../lib/errors";
import {
  testList,
  type Chosen,
  type Ended,
  type FileReport,
  type RunReport,
  type TestGroup,
  type TestList,
} from "../lib/testList";

/** Tests of one group to run: all of them, or the chosen ones. */
export interface RunTarget {
  group: string;
  chosen: Chosen[] | null;
}

/** Why a group has no results, or not all. */
export interface GroupProblem {
  ended: Exclude<Ended, "finished">;
  detail: string | null;
}

interface Run {
  id: string;
  /** The groups that are still to come, the first of which runs now. */
  targets: RunTarget[];
  stopping: boolean;
}

interface TestListStore {
  list: TestList | null;
  looking: boolean;
  error: string | null;
  /** What came out last, by [`fileKey`]. Kept here and not in the panel, so that it
   * is still there when the panel was closed in between. */
  results: Readonly<Record<string, FileReport>>;
  problems: Readonly<Record<string, GroupProblem>>;
  run: Run | null;
  look: () => Promise<void>;
  start: (targets: RunTarget[]) => Promise<void>;
  stop: () => void;
}

export const fileKey = (group: string, path: string) => `${group}\n${path}`;

/** Between two tries to stop: the first can come before the tool has started. */
const STOP_AGAIN = 400;

/** The fresh list, with the tests that only an earlier run made known. */
function withAdded(fresh: TestList, before: TestList | null): TestList {
  const added = new Map<string, TestGroup["files"][number]["tests"]>();
  for (const group of before?.groups ?? []) {
    for (const file of group.files) {
      const tests = file.tests.filter((test) => test.added);
      if (tests.length > 0) added.set(fileKey(group.id, file.path), tests);
    }
  }
  if (added.size === 0) return fresh;
  return {
    ...fresh,
    groups: fresh.groups.map((group) => ({
      ...group,
      files: group.files.map((file) => {
        const known = new Set(file.tests.map((test) => test.id));
        const more = (added.get(fileKey(group.id, file.path)) ?? []).filter((test) => !known.has(test.id));
        return more.length > 0 ? { ...file, tests: [...file.tests, ...more] } : file;
      }),
    })),
  };
}

/** Puts what a run reported over what was known. A file that ran as a whole loses
 * its old results; otherwise the tests that did not run keep theirs. */
function withReport(
  results: TestListStore["results"],
  target: RunTarget,
  report: RunReport,
): TestListStore["results"] {
  const next = { ...results };
  for (const file of report.files) {
    const key = fileKey(report.group.id, file.path);
    const before = next[key];
    const isPart = target.chosen?.some((chosen) => chosen.path === file.path && chosen.tests) ?? false;
    next[key] = isPart && before && !file.failure
      ? { ...file, tests: { ...before.tests, ...file.tests } }
      : file;
  }
  return next;
}

export const useTestListStore = create<TestListStore>((set, get) => ({
  list: null,
  looking: false,
  error: null,
  results: {},
  problems: {},
  run: null,

  look: async () => {
    if (get().looking) return;
    set({ looking: true });
    try {
      const fresh = await testList.find();
      set((state) => {
        const same = state.list?.folder === fresh.folder;
        return {
          list: same ? withAdded(fresh, state.list) : fresh,
          error: null,
          ...(same ? {} : { results: {}, problems: {} }),
        };
      });
    } catch (reason) {
      set({ list: null, results: {}, problems: {}, error: errorMessage(reason) });
    } finally {
      set({ looking: false });
    }
  },

  start: async (targets) => {
    if (get().run || targets.length === 0) return;
    const folder = get().list?.folder;
    const id = crypto.randomUUID();
    set({ run: { id, targets, stopping: false }, error: null });
    try {
      for (const target of targets) {
        if (get().run?.stopping) break;
        const report = await testList.run(id, target.group, target.chosen);
        // Another folder was opened in the meantime.
        if (get().list?.folder !== folder) break;
        set((state) => {
          const { [target.group]: _before, ...problems } = state.problems;
          return {
            list: state.list && {
              ...state.list,
              groups: state.list.groups.map((group) => (group.id === target.group ? report.group : group)),
            },
            results: withReport(state.results, target, report),
            problems: report.ended === "finished"
              ? problems
              : { ...problems, [target.group]: { ended: report.ended, detail: report.detail } },
            run: state.run && { ...state.run, targets: state.run.targets.slice(1) },
          };
        });
      }
    } catch (reason) {
      set({ error: errorMessage(reason) });
    } finally {
      set({ run: null });
    }
  },

  stop: () => {
    const { run } = get();
    if (!run || run.stopping) return;
    set({ run: { ...run, stopping: true } });
    const again = () => {
      if (get().run?.id !== run.id) return;
      void testList.stop(run.id).catch(() => undefined);
      setTimeout(again, STOP_AGAIN);
    };
    again();
  },
}));
