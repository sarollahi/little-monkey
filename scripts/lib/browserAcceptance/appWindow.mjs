/**
 * Stands in for the app's window, the one part of Little Monkey that the suite
 * does not run: it is a desktop program with a window of its own. It answers what
 * the extension's panel asks, as `src/lib/browserPanel.ts` does, in the folder in
 * which `answer_questions` in chrome_bridge.rs does, and has the real runner
 * answer each message.
 */
import { spawn } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";

import { ANSWER, REQUEST, read, write } from "./helperFiles.mjs";
import { sleep, until } from "./wait.mjs";

/** What the app offers in a run, as `chatModelChoice` in chatModels.ts tells it. The
 * test of this file has the app itself make this list. */
export const MODELS = [
  { key: "ollama:first", name: "first", where: "local", group: "Ollama" },
  { key: "ollama:second", name: "second", where: "local", group: "Ollama" },
  { key: "provider:openai:third", name: "third", where: "cloud", group: "OpenAI", efforts: ["low", "medium", "high"] },
];

/** What the panels show, and what a step in one of them changes. No files and no
 * programs, so that a test can hold it against the app's own code. */
export class Panels {
  /**
   * `models` are like {@link MODELS}: with `efforts` where the model can be told how
   * long to think. `bind` connects a chat to a
   * tab or throws, `unbind` ends that, and `send` has a chat answered.
   */
  constructor({ models, bind, unbind, send }) {
    Object.assign(this, { models, bind, unbind, send });
    this.model = models[0].key;
    this.effort = null;
    this.failed = null;
    this.chats = new Map();
    this.open = new Map();
  }

  chosen() {
    return this.models.find(({ key }) => key === this.model);
  }

  carryOut({ panel, op, chat, text, scope, choice }) {
    const known = (chat && this.chats.get(chat)) || null;
    if (op === "close") {
      this.open.delete(panel);
      return;
    }
    this.open.set(panel, chat ?? null);
    this.failed = null;
    if (op === "send" && text?.trim()) {
      const target = known ?? { id: randomUUID(), messages: [], working: false, failed: null };
      this.chats.set(target.id, target);
      this.open.set(panel, target.id);
      target.failed = null;
      target.messages.push({ role: "user", text: text.trim() });
      try {
        // Before the turn begins: it looks up then which tab it belongs to.
        if (scope) this.bind(target.id, scope);
      } catch (error) {
        target.failed = error.message;
        return;
      }
      this.send(target);
    } else if (op === "detach" && known) {
      this.unbind(known.id);
    } else if (op === "model" && choice) {
      if (this.models.some(({ key }) => key === choice)) this.model = choice;
      else this.failed = "This model is not available any more";
      this.effort = null;
    } else if (op === "effort") {
      if (!choice || this.chosen().efforts?.includes(choice)) this.effort = choice ?? null;
    }
  }

  /** All chats share it, so it is the same in each panel. */
  choice() {
    return {
      models: this.models.map(({ key, name, where, group }) => ({ key, name, where, group })),
      model: this.model,
      loading: false,
      efforts: this.chosen().efforts ?? [],
      effort: this.effort,
    };
  }

  views() {
    return Object.fromEntries([...this.open].map(([panel, id]) => [panel, { ...this.view(id), choice: this.choice() }]));
  }

  view(id) {
    if (id === null) return { chat: null, title: "", messages: [], working: false, activity: "", asks: false, failed: this.failed };
    const chat = this.chats.get(id);
    if (!chat) return { chat: id, gone: true };
    return {
      chat: id,
      title: chat.messages[0].text.slice(0, 40),
      messages: chat.messages,
      working: chat.working,
      activity: "",
      asks: false,
      approval: null,
      failed: chat.failed ?? this.failed,
    };
  }
}

export class AppWindow {
  /** `app` is the {@link AppSide}, and `address` where the models answer. */
  constructor(app, { models, address }) {
    Object.assign(this, { app, address });
    this.questions = join(app.directory, "questions");
    this.shown = join(app.directory, "panels.json");
    /** Everything that the extension has asked for, and the questions of the runner. */
    this.steps = [];
    this.asked = [];
    /** What the user answers to the runner. */
    this.decide = () => "allow-for-run";
    this.turns = [];
    this.panels = new Panels({
      models,
      bind: (chat, scope) => this.bind(chat, scope),
      unbind: (chat) => this.unbind(chat),
      send: (chat) => this.answer(chat),
    });
  }

  note(chat) {
    return join(this.app.directory, `chat-${createHash("sha256").update(chat).digest("hex")}.json`);
  }

  /** As `chrome_bind_chat` does: the browser with that session has to be there. */
  bind(chat, { id, tab }) {
    if (!this.app.connections().some((connection) => this.app.hasSession(connection, id))) throw new Error(this.app.facts.gone);
    write(this.note(chat), JSON.stringify({ id, tab, ended: false }));
  }

  unbind(chat) {
    const found = read(this.note(chat));
    if (found) write(this.note(chat), JSON.stringify({ ...found, ended: true }));
  }

  answer(chat) {
    // One after the other, as the app's queue does it.
    const turn = (chat.turn ?? Promise.resolve()).then(async () => {
      chat.working = true;
      const text = chat.messages.findLast(({ role }) => role === "user").text;
      const history = chat.messages.slice(0, chat.messages.findLastIndex(({ role }) => role === "user"))
        .map(({ role, text: content }) => ({ role, content }));
      try {
        const { name } = this.panels.chosen();
        const { status, final_message: said } = await this.app.turn({
          chat: chat.id, text, history, model: { name, url: this.address },
          decide: (question) => {
            this.asked.push({ chat: chat.id, question: question.question });
            return this.decide(question);
          },
        });
        if (status === "ok") chat.messages.push({ role: "assistant", text: said });
        else chat.failed = said;
      } catch (error) {
        chat.failed = error.message;
      } finally {
        chat.working = false;
      }
    });
    chat.turn = turn;
    this.turns.push(turn);
  }

  /**
   * Opens it. Who answers in a folder is a program that runs, named by its number
   * and its start in the units of this system. The app's program writes that down
   * for itself, so one of them, with a home of its own, lends its name.
   */
  async open() {
    this.app.refuseWhenOver();
    const home = join(this.app.home, `window-${randomUUID().slice(0, 8)}`);
    mkdirSync(home);
    const env = { ...this.app.env, HOME: home, XDG_DATA_HOME: join(home, "data") };
    const data = process.platform === "darwin" ? join(home, "Library/Application Support") : env.XDG_DATA_HOME;
    this.program = spawn(this.app.program, [`chrome-extension://${this.app.facts.extensionId}/`], { env, stdio: ["pipe", "ignore", "ignore"] });
    const own = join(data, "com.littlemonkey.app/chrome/connections", String(this.program.pid), "helper.json");
    await until("the start of the program that stands for the app's window", () => existsSync(own));
    // Left from before: nobody follows those chats any more.
    rmSync(this.shown, { force: true });
    rmSync(this.questions, { recursive: true, force: true });
    mkdirSync(this.questions, { mode: 0o700 });
    copyFileSync(own, join(this.questions, "helper.json"));
    this.panels.open.clear();
    this.running = true;
    this.serving = this.serve();
  }

  async serve() {
    let told = "{}";
    while (this.running) {
      for (const name of readdirSync(this.questions).filter((one) => one.endsWith(REQUEST))) {
        const path = join(this.questions, name);
        const step = JSON.parse(readFileSync(path, "utf8"));
        rmSync(path);
        this.steps.push(step);
        if (step.type === "panel") this.panels.carryOut(step);
        write(join(this.questions, name.replace(REQUEST, ANSWER)), JSON.stringify({ Ok: null }));
      }
      const views = JSON.stringify(this.panels.views());
      if (views !== told) {
        told = views;
        if (views === "{}") rmSync(this.shown, { force: true });
        else write(this.shown, views);
      }
      await sleep(50);
    }
  }

  /** The chat in which somebody wrote `text`. */
  chatOf(text) {
    return [...this.panels.chats.values()].find(({ messages }) => messages.some((message) => message.role === "user" && message.text === text))?.id;
  }

  /** The tab that the app has written down for that chat, as the runner reads it. */
  bindingOf(text) {
    const { id, tab } = read(this.note(this.chatOf(text)));
    return { id, tab };
  }

  /** What the panels have asked for with `op`, oldest first. */
  heard(op) {
    return this.steps.filter((step) => step.type === "panel" && step.op === op);
  }

  async close() {
    this.running = false;
    await this.serving;
    if (this.program && this.program.exitCode === null && this.program.signalCode === null) {
      const ended = new Promise((done) => this.program.once("exit", done));
      this.program.kill("SIGKILL");
      await ended;
    }
  }
}
