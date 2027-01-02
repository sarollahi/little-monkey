// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";
import { mountChoice } from "./model-choice.js";

const models = [
  { key: "local:qwen", name: "Qwen 3", where: "local", group: "" },
  { key: "ollama:big", name: "big-cloud", where: "cloud", group: "Ollama" },
  { key: "ollama:small", name: "small", where: "local", group: "Ollama" },
  { key: "provider:openai:gpt", name: "gpt", where: "cloud", group: "OpenAI" },
];
const text = (key, ...values) => [key, ...values].join(" ");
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

it("lets the chat follow the app again, and says where that model runs", () => {
  const choice = { models, model: "ollama:small", loading: false, efforts: [], effort: null, own: true, app: { name: "gpt", where: "cloud" } };
  show(choice);
  const [follow] = find("model").options;
  expect([follow.value, follow.textContent]).toEqual(["", "sameAsApp gpt · inTheCloud"]);
  expect(find("model").value).toBe("ollama:small");
  find("model").value = "";
  find("model").dispatchEvent(new Event("change"));
  expect(tell).toHaveBeenCalledWith("model", { choice: null });

  show({ ...choice, model: "provider:openai:gpt", own: false });
  expect(find("model").selectedOptions[0]).toBe(find("model").options[0]);
  // The same model, chosen for this chat, is another choice.
  find("model").value = "provider:openai:gpt";
  find("model").dispatchEvent(new Event("change"));
  expect(tell).toHaveBeenLastCalledWith("model", { choice: "provider:openai:gpt" });
});

it("does not show another model in place of one that is gone", () => {
  show({ models, model: null, loading: false, efforts: [], effort: null, own: true, app: { name: "gpt", where: "cloud" } });
  expect(find("model").selectedOptions[0].textContent).toBe("chooseModel");
  expect([...find("model").options].filter(({ disabled }) => disabled)).toHaveLength(1);
  find("model").value = "";
  find("model").dispatchEvent(new Event("change"));
  expect(tell).toHaveBeenCalledWith("model", { choice: null });
});

it("offers no way back to an app that has one choice for all chats", () => {
  show({ models, model: "ollama:small", loading: false, efforts: [], effort: null });
  expect([...find("model").options].map(({ value }) => value)).toEqual(models.map(({ key }) => key));
});

it("shows that there is no model yet, and nothing when the app does not say", () => {
  show({ models: [], model: null, loading: false, efforts: [], effort: null });
  expect(find("model").disabled).toBe(true);
  expect(find("model").selectedOptions[0].textContent).toBe("noModel");
  show(undefined);
  expect(find("choice").hidden).toBe(true);
});
