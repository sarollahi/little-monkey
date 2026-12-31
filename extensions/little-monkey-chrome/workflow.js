/**
 * The part of the panel where the user records steps, looks them over, and has
 * the app keep them as a task, once or on a schedule.
 */
import { isPaired, signText } from "./approval.js";
import { mountRecorder } from "./recorder.js";

/** What the app takes as the signature of a workflow, see chrome_approvals.rs. */
const workflowText = (workflow) => `little-monkey workflow 1\n${workflow}`;

/** `binding` knows the connected tabs, `text` finds a text by its name, and
 * `tell` passes a step on to the app. */
export function mountWorkflow(binding, text, tell) {
  const find = (id) => document.getElementById(id);
  const words = {
    open: (step) => text("didOpen", step.text),
    click: (step) => text("didClick", step.name || step.kind),
    type: (step) => text("didType", step.text, step.name || text("aField")),
    secret: (step) => text("didSecret", step.name || text("aField")),
    choose: (step) => text("didChoose", step.text, step.name || text("aList")),
    enter: () => text("didEnter"),
  };
  let done = null;

  function list(steps, removable) {
    find("recorded").replaceChildren(...steps.map((step, at) => {
      const item = document.createElement("li");
      const said = document.createElement("span");
      said.textContent = words[step.do]?.(step) ?? "";
      item.append(said);
      if (removable) {
        const drop = document.createElement("button");
        drop.type = "button";
        drop.textContent = "×";
        drop.setAttribute("aria-label", text("dropStep", said.textContent));
        drop.addEventListener("click", () => {
          done.steps.splice(at, 1);
          draw();
        });
        item.append(drop);
      }
      return item;
    }));
    find("recorded").lastElementChild?.scrollIntoView?.({ block: "nearest" });
  }

  const recorder = mountRecorder(binding.tabs, (steps) => list(steps, false));

  function draw() {
    const recording = recorder.recording();
    find("record").hidden = !binding.connected() || recording || Boolean(done);
    find("workflow").hidden = !recording && !done;
    find("recordingNow").hidden = !recording;
    find("stopRecording").hidden = !recording;
    find("keep").hidden = !done;
    find("save").disabled = !done?.steps.length;
    find("at").hidden = find("when").value === "";
    if (done) list(done.steps, true);
  }

  function end() {
    done = null;
    find("taskName").value = "";
    find("when").value = "";
    draw();
  }

  find("record").addEventListener("click", async () => {
    find("saved").textContent = "";
    await recorder.start();
    draw();
  });
  find("stopRecording").addEventListener("click", () => {
    done = recorder.stop();
    draw();
    find("taskName").focus();
  });
  find("discard").addEventListener("click", end);
  find("when").addEventListener("change", draw);
  find("keep").addEventListener("submit", async (event) => {
    event.preventDefault();
    const name = find("taskName").value.trim();
    if (!name || !done?.steps.length) return;
    const when = find("when").value;
    const workflow = JSON.stringify({ name, ...done, schedule: when ? { when, at: find("at").value || "09:00", day: new Date().getDay() } : null });
    // A schedule runs by itself later, so the app wants to be sure who asks.
    const paired = await isPaired();
    const signature = paired ? await signText(workflowText(workflow)) : null;
    const error = await tell("workflow", { workflow, signature });
    find("saved").textContent = error ? text("askFailed") : when && !paired ? text("savedOff") : text("saved");
    if (!error) end();
  });
  draw();
  return draw;
}
