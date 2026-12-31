// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";
import { mountChoice } from "./model-choice.js";

const models = [
  { key: "local:qwen", name: "Qwen 3", where: "local", group: "" },
  { key: "ollama:big", name: "big-cloud", where: "cloud", group: "Ollama" },
  { key: "ollama:small", name: "small", where: "local", group: "Ollama" },
  { key: "provider:openai:gpt", name: "gpt", where: "cloud", group: "OpenAI" },
];
const text = (key) => key;
const tell = vi.fn();
const find = (id) => document.getElementById(id);
let show;

beforeEach(() => {
  tell.mockClear();
  document.body.innerHTML = '<div id="choice" hidden><select id="model"></select><select id="effort"></select></div>';
  show = mountChoice(text, tell);
});

it("says for each model whether the page leaves this computer", () => {
  show({ models, model: "ollama:small", loading: false, efforts: [], effort: null });
  expect([...document.querySelectorAll("optgroup")].map(({ label }) => label))
    .toEqual(["onThisComputer", "Ollama · inTheCloud", "Ollama · onThisComputer", "OpenAI · inTheCloud"]);
  expect(find("model").value).toBe("ollama:small");
  expect(find("effort").hidden).toBe(true);
});

it("passes the choice on and leaves the list alone while nothing changes", () => {
  const choice = { models, model: "provider:openai:gpt", loading: false, efforts: ["low", "high"], effort: "high" };
  show(choice);
  const before = document.querySelector("option");
  show(structuredClone(choice));
  expect(document.querySelector("option")).toBe(before);

  find("model").value = "local:qwen";
  find("model").dispatchEvent(new Event("change"));
  expect(tell).toHaveBeenCalledWith("model", { choice: "local:qwen" });
  expect(find("effort").value).toBe("high");
  find("effort").value = "";
  find("effort").dispatchEvent(new Event("change"));
  expect(tell).toHaveBeenCalledWith("effort", { choice: null });
});

it("shows that there is no model yet, and nothing when the app does not say", () => {
  show({ models: [], model: null, loading: false, efforts: [], effort: null });
  expect(find("model").disabled).toBe(true);
  expect(find("model").selectedOptions[0].textContent).toBe("noModel");
  show(undefined);
  expect(find("choice").hidden).toBe(true);
});
