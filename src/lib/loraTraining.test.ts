import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { translate } from "./i18n";
import { en } from "./i18n/locales/enAll";
import { asProblem, axisTicks, editedSettings, NUMBER_SETTINGS, problemText, type Settings } from "./loraTraining";

const rust = (file: string) => readFileSync(new URL(`../../src-tauri/src/lora_training/${file}`, import.meta.url), "utf8");
/** The variants of an enum without values, as serde writes them. */
function variants(source: string, name: string): string[] {
  const body = source.split(`pub enum ${name} {`)[1]?.split("\n}")[0] ?? "";
  return [...body.matchAll(/^ {4}([A-Z]\w*),/gm)].map(([, variant]) => variant[0].toLowerCase() + variant.slice(1));
}

describe("the words for what the backend says", () => {
  it.each([
    ["problem", "problem.rs", "ProblemCode", 46],
    ["skip", "dataset.rs", "SkipReason", 6],
    ["state", "store.rs", "RunState", 4],
    ["phase", "store.rs", "Phase", 4],
  ])("has a text for every %s", (family, file, name, count) => {
    const codes = variants(rust(file), name);
    expect(codes).toHaveLength(count);
    const texts = Object.keys(en).filter((key) => key.startsWith(`LoraTraining.${family}.`));
    expect(texts.sort()).toEqual(codes.map((code) => `LoraTraining.${family}.${code}`).sort());
  });

  it("has a name for every setting", () => {
    const names = [...rust("trainer.rs").split("pub struct Settings {")[1].split("\n}")[0].matchAll(/pub (\w+):/g)]
      .map(([, name]) => name.replace(/_(\w)/g, (_, letter: string) => letter.toUpperCase()));
    expect(names).toHaveLength(NUMBER_SETTINGS.length + 2);
    for (const name of names) expect(en).toHaveProperty([`LoraTraining.setting.${name}`]);
  });

  it("only uses values that the backend sends", () => {
    const sent = new Set([...`${rust("dataset.rs")}${rust("preflight.rs")}${rust("trainer.rs")}${rust("runner.rs")}${rust("store.rs")}${rust("base_model.rs")}${rust("pytorch.rs")}${rust("../lora_training.rs")}`
      .matchAll(/\.with\(\s*"(\w+)"/g)].map(([, name]) => name));
    for (const [key, text] of Object.entries(en)) {
      if (!key.startsWith("LoraTraining.problem.")) continue;
      for (const [, name] of text.matchAll(/\{\{(\w+)\}\}/g)) expect(sent, `${key} uses ${name}`).toContain(name);
    }
  });

  it("puts sizes and names of settings into words", () => {
    const problem = { code: "notEnoughDisk", params: { neededBytes: String(3 * 1024 ** 3), freeBytes: "1048576" } };
    expect(problemText(translate, problem)).toBe("3.00 GB of disk space is needed, and 1.00 MB is free.");
    expect(problemText(translate, { code: "settingOutOfRange", params: { setting: "batchSize", low: "1", high: "64" } }))
      .toBe("Examples per step must be between 1 and 64.");
  });

  it("takes an error that is no problem as one", () => {
    expect(asProblem({ code: "mlxBusy" })).toEqual({ code: "mlxBusy" });
    expect(asProblem("invalid args")).toEqual({ code: "storageFailed", detail: "invalid args" });
  });
});

describe("the settings a person types", () => {
  const suggested: Settings = {
    steps: 75, learningRate: 1e-5, batchSize: 4, layers: 16, rank: 8, scale: 20, dropout: 0,
    maxSequenceLength: 2048, answersOnly: true, saveMemory: false, seed: 42,
  };

  it("keeps the suggestion where nothing was typed", () => {
    expect(editedSettings(suggested, {})).toEqual(suggested);
    expect(editedSettings(suggested, { steps: " 12 ", learningRate: "2e-4", saveMemory: true }))
      .toEqual({ ...suggested, steps: 12, learningRate: 2e-4, saveMemory: true });
  });

  it.each([{ steps: "" }, { steps: "1.5" }, { seed: "-1" }, { learningRate: "fast" }, { scale: "Infinity" }])(
    "does not start with %o",
    (edits) => expect(editedSettings(suggested, edits)).toBeNull(),
  );
});

describe("the axis of the loss curve", () => {
  it.each([[[2.31, 0.4]], [[3]], [[0]], [[0.0012, 0.0019]], [[118, 7]]])("covers %o with round numbers", (values) => {
    const ticks = axisTicks(values);
    expect(ticks.length).toBeGreaterThanOrEqual(2);
    expect(ticks.length).toBeLessThanOrEqual(6);
    expect(ticks[0]).toBeLessThanOrEqual(Math.min(...values));
    expect(ticks[ticks.length - 1]).toBeGreaterThanOrEqual(Math.max(...values));
    for (const tick of ticks) expect(String(tick).length).toBeLessThanOrEqual(7);
  });
});
