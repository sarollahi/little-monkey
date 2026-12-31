/**
 * Which model answers. The app has the models and the choice; this shows both
 * and passes on what the user picks. All chats of the app share the choice.
 */
const EFFORTS = { low: "effortLow", medium: "effortMedium", high: "effortHigh", xhigh: "effortExtra", max: "effortMost" };

function option(value, label) {
  const made = document.createElement("option");
  made.value = value;
  made.textContent = label;
  return made;
}

/** The models by what they belong to, in the order in which the app has them. */
export function grouped(models) {
  const groups = new Map();
  for (const model of models) {
    const name = `${model.where} ${model.group}`;
    if (!groups.has(name)) groups.set(name, { where: model.where, group: model.group, models: [] });
    groups.get(name).models.push(model);
  }
  return [...groups.values()];
}

/** `text` finds a text by its name, and `tell` passes a step on to the app. */
export function mountChoice(text, tell) {
  const find = (id) => document.getElementById(id);
  const model = find("model");
  const effort = find("effort");
  model.setAttribute("aria-label", text("model"));
  effort.setAttribute("aria-label", text("effort"));
  let drawn = "";

  model.addEventListener("change", () => void tell("model", { choice: model.value }));
  effort.addEventListener("change", () => void tell("effort", { choice: effort.value || null }));

  return (choice) => {
    find("choice").hidden = !choice;
    if (!choice) return;
    const next = JSON.stringify(choice);
    // A list that is open would close when it is made anew.
    if (next === drawn) return;
    drawn = next;
    model.replaceChildren(...grouped(choice.models).map(({ where, group, models }) => {
      const made = document.createElement("optgroup");
      // Whether the page leaves this computer is what the user has to know.
      const place = where === "local" ? text("onThisComputer") : text("inTheCloud");
      made.label = [group, place].filter(Boolean).join(" · ");
      made.append(...models.map(({ key, name }) => option(key, name)));
      return made;
    }));
    if (!choice.model) model.prepend(option("", choice.models.length ? text("chooseModel") : text("noModel")));
    model.value = choice.model ?? "";
    model.disabled = choice.models.length === 0;
    model.toggleAttribute("aria-busy", choice.loading);
    effort.hidden = choice.efforts.length === 0;
    effort.replaceChildren(option("", text("effortDefault")), ...choice.efforts.map((level) => option(level, text(EFFORTS[level]))));
    effort.value = choice.effort ?? "";
  };
}
