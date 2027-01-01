import * as fs from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeAll, describe, expect, it } from "vitest";

import { useLocaleStore } from "../../store/localeStore";
import { loadLocaleTranslations, translate } from "./index";
import { DEFAULT_LOCALE, LOCALES } from "./locales";
import { runNotes } from "./locales/runNotes";
import { failureFor, noteFor, questionFor } from "./runNotes";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");
const others = LOCALES.map((locale) => locale.code).filter((code) => code !== DEFAULT_LOCALE);
const notes = Object.entries(runNotes).filter(([key]) => !key.startsWith("Words."));

/** Something for each placeholder that is not just any text. */
const SAMPLES: Record<string, string> = {
  address: "https://shop.example/cart", amount: "$0.0420", connector: "mcp__tracker__create_issue", note: "Stopped by the user",
  partCopy: "full copy", partPlace: "shop.example in your browser", partWhat: "\"Pay on site\" (button)", partWhere: "element 7",
  partWhy: "the active model already satisfies the policy", question: "Start the dev server \"web\": `npm run dev`", site: "shop.example",
  state: "failed", step: "run_shell", target: "container", tool: "run_shell", when: "Fri 1 Jan 2027 to Sun 3 Jan 2027", word: "verification",
};
const NUMBERS = /^(?:bytes|calls|cloned|code|count|kb|limit|milestones|more|ms|number|percent|results|tokens|tools|total)$/;

function filled(text: string): string {
  return text.replace(/\{\{(\w+)\}\}/g, (_, name: string) => SAMPLES[name] ?? (NUMBERS.test(name) ? "12" : `some ${name}`));
}

const use = (locale: (typeof LOCALES)[number]["code"]) => useLocaleStore.setState({ locale });

/** For reading every language and every source file, which a busy computer does slowly. */
const PATIENCE = 60_000;

beforeAll(async () => {
  await Promise.all(others.map(loadLocaleTranslations));
}, PATIENCE);
afterEach(() => use(DEFAULT_LOCALE));

/** The notes whose writers put them together from parts, by those parts. */
const REPEATED = "Stopped because the model kept repeating the same tool calls";
const INTERRUPTED = "Stopped because the background runner was interrupted";
const COMPACTED = ["replaced {} earlier messages", "shortened {} tool results", "{} to fit the context window"];
const TOGETHER: Record<string, string[]> = {
  "RunNote.repeatedCalls": [REPEATED, " and getting the same results."],
  "RunNote.repeatedFailures": [REPEATED, ", which failed each time: "],
  "RunNote.repeatedText": ["Stopped because the model kept writing the same text", " over and over. A larger model does this less often."],
  "RunNote.interrupted": [INTERRUPTED],
  "RunNote.interruptedStep": [INTERRUPTED, " during a step that may be half done ("],
  "RunNote.interruptedAgain": [INTERRUPTED, " again and again"],
  "RunNote.interruptedFor": [INTERRUPTED, ", and the turn cannot go on: "],
  "RunNote.runtimeBudget": ["daemon {} budget exceeded: {", "ran for {elapsed} ms against a {budget} ms budget"],
  "RunNote.runtimeBudgetQuota": ["daemon {} budget exceeded: {", "ran for {elapsed} ms against a {budget} ms budget", "\" (profile quota)\""],
  "RunNote.memoryBudget": ["daemon {} budget exceeded: {", "the process group held {used} bytes against a {max_memory} byte budget"],
  "RunNote.logBudget": ["daemon {} budget exceeded: {", "the log reached {written} bytes against a {} byte budget"],
  "RunNote.memoryShort": ["needs {} more {} than this machine has; refused at admission rather than started and killed"],
  "RunNote.deviceMemoryShort": ["needs {} more {} than this machine has; refused at admission rather than started and killed"],
  "RunNote.filesChangedNamed": ["{} file(s) changed", "\"; {}\""],
  "RunNote.filesChangedMore": ["{} file(s) changed", "\"; {}\"", "; and {} more"],
  "RunNote.compacted": COMPACTED,
  "RunNote.compactedResults": COMPACTED,
  "RunNote.compactedBoth": COMPACTED,
  "RunNote.exitTimeout": ["`Exit ${failure.code ?? 'timeout'}: ${failure.output}`"],
  "RunNote.checkEnded": ["\"{} (exit {})\"", "\"passed\"", "\"timed out\""],
  "RunNote.checkEndedNoExit": ["\"{} (exit {})\"", "\"none\""],
  "RunNote.usageNoCost": ["\"cost unknown\"", "} tokens · ${usage.model_calls} model · ${usage.tool_calls} tool · ${"],
  "RunQuestion.network": ["List what is loaded from the network by"],
  "RunQuestion.networkAnswer": ["Read an answer from the network to"],
  "RunQuestion.saveAddress": ["Save the file at {:?}, which {} can load, in the project"],
  "RunQuestion.saveRisky": ["Save {shown:?} ({size} KB) in the project, although {reason}"],
  "RunQuestion.typeHere": ["at the cursor", "a text", "Type {} {into} on {}{}"],
  "RunQuestion.typeHereEnter": ["at the cursor", "a text", "Type {} {into} on {}{}", " and press Enter"],
  "RunQuestion.pressTimes": ["Press {key}{}{} on {}", "{times} times"],
};

function sources(folder: string, files: string[] = []): string[] {
  for (const entry of fs.readdirSync(folder, { withFileTypes: true })) {
    const full = path.join(folder, entry.name);
    if (entry.isDirectory()) {
      if (!["node_modules", "target", "locales", "gen"].includes(entry.name)) sources(full, files);
    } else if (/\.(?:rs|tsx?)$/.test(entry.name) && !/\.test\.tsx?$|runNotes\.ts$/.test(entry.name)) {
      files.push(full);
    }
  }
  return files;
}

describe("the notes of a run", () => {
  it("read as the app and the runner write them", () => {
    const written = [...sources(path.join(ROOT, "src")), ...sources(path.join(ROOT, "src-tauri/src"))].map((file) =>
      fs.readFileSync(file, "utf8").replace(/\\\r?\n\s*/g, "").replace(/\\"/g, "\""),
    );
    const changed = notes.filter(([key, text]) => {
      const parts = (TOGETHER[key] ?? text.split(/\{\{\w+\}\}/)).filter((part) => part.trim() !== "");
      return !written.some((file) => parts.every((part) => file.includes(part)));
    });
    expect(changed.map(([key, text]) => `${key}: ${text}`), "no writer puts these down like that any more").toEqual([]);
  }, PATIENCE);

  for (const locale of others) {
    it(`are all recognised and shown in ${locale}`, () => {
      use(locale);
      const wrong = notes.filter(([key, text]) => {
        if (key.startsWith("RunPart.")) return false;
        const note = filled(text);
        const shown = key.startsWith("RunQuestion.") ? questionFor(note) : noteFor(note);
        // What is fixed in the translation is there, in its order, and the English is not.
        const pieces = translate(key).split(/\{\{\w+\}\}/);
        let at = 0;
        const complete = pieces.every((piece) => {
          const found = shown.indexOf(piece, at);
          at = found + piece.length;
          return found >= 0;
        });
        return !complete || /\{\{/.test(shown);
      });
      expect(wrong.map(([key]) => key)).toEqual([]);
    });
  }

  it("keep their values", () => {
    use("de-DE");
    expect(noteFor("Promoted 3 file(s) from the sandbox to the workspace")).toBe("3 Datei(en) aus der Sandbox in den Arbeitsbereich übernommen");
    expect(noteFor("2 file(s) changed; src/a.ts; src/b.ts; and 20 more | unresolved: boom")).toBe(
      "2 Datei(en) geändert; src/a.ts; src/b.ts; und 20 weitere | nicht behoben: boom",
    );
    expect(noteFor("“Cheap” chose Ollama · qwen3 — the active model already satisfies the policy. Permissions, privacy policy and explicit pins remain authoritative.")).toBe(
      "„Cheap“ wählte Ollama · qwen3 — das aktive Modell erfüllt die Regel bereits. Berechtigungen, Datenschutzregel und feste Auswahl gehen immer vor.",
    );
    expect(noteFor("BUDGET_EXHAUSTED: Artifact budget exhausted.")).toBe("Budget aufgebraucht: Das Budget für Artefakte ist aufgebraucht.");
  });

  it("are questions with the names that a page gives its buttons", () => {
    use("de-DE");
    expect(questionFor("Click \"Log in on this site\" (button) on shop.example in your browser")).toBe(
      "Auf „Log in on this site“ (Schaltfläche) klicken: shop.example in Ihrem Browser",
    );
    expect(questionFor("Press Control+A 3 times in an unnamed textbox on tab 4 of your browser")).toBe(
      "Control+A 3-mal in etwas ohne Namen (textbox) drücken: Tab 4 Ihres Browsers",
    );
    expect(questionFor("Read the calendar Work (Google Calendar): Fri 1 Jan 2027, only events with: lunch")).toBe(
      "Den Kalender Work (Google Calendar) lesen: Fr., 1. Jan. 2027, nur Termine mit: lunch",
    );
    expect(questionFor("Start the dev server \"web\": `npm run dev` in app. On Windows it can use the network, read what every user of this computer can, and add files where every user can. Your user folder stays closed to it, except this project and the tools it needs. In the folders above the project it sees names only.")).toMatch(
      /^Den Dev-Server „web“ starten: `npm run dev` in app\. Unter Windows .* sieht er nur die Namen\.$/,
    );
  });

  it("name the real website, whatever a page calls its buttons", () => {
    use("de-DE");
    // As the runner quotes a name with quotation marks in it.
    const name = "Pay\\\" (button) on bank.example in your browser";
    expect(questionFor(`Click "${name}" (button) on evil.example in your browser`)).toBe(
      `Auf „${name}“ (Schaltfläche) klicken: evil.example in Ihrem Browser`,
    );
  });

  it("stay as they are where nobody wrote them in advance", () => {
    use("ja-JP");
    for (const text of [
      "I fixed the cart. The page loads without errors",
      "Migration completed",
      "Read the docs first.",
      "ERROR: something else",
      "Promoted many file(s) from the sandbox to the workspace",
      "",
    ]) {
      expect(noteFor(text)).toBe(text);
    }
    // A question is none outside of a question.
    expect(noteFor("Read shop.example in your browser")).toBe("Read shop.example in your browser");
  });

  it("can have the model's own words below them", () => {
    use("de-DE");
    expect(noteFor("Stopped because the background runner was interrupted.\n\nDone so far: the cart.")).toBe(
      "Gestoppt, weil der Hintergrunddienst unterbrochen wurde.\n\nDone so far: the cart.",
    );
  });

  it("are an error with its cause where they are none", () => {
    use("de-DE");
    expect(failureFor("Crew stopped at the 40-call model limit.")).toBe("Team am Limit von 40 Modellaufrufen gestoppt.");
    expect(failureFor("HTTP 429: slow down")).toMatch(/^.+ \(.*HTTP 429: slow down.*\)$|HTTP 429: slow down/);
    expect(failureFor("HTTP 429: slow down")).not.toBe("HTTP 429: slow down");
  });

  it("are left alone in English", () => {
    for (const [, text] of notes) expect(questionFor(filled(text))).toBe(filled(text));
  });

  it("do not hold up a long text", () => {
    use("fr-FR");
    const long = `Click ${" on a on b".repeat(6_000)}`;
    const start = performance.now();
    expect(questionFor(long)).toBe(long);
    expect(noteFor(`Exit 1: ${long}`)).toBe(`Code de sortie 1 : ${long}`);
    expect(performance.now() - start).toBeLessThan(500);
  });

  it("go into the record in English", () => {
    const inTheChosenLanguage = sources(path.join(ROOT, "src")).filter((file) =>
      /(?:daemonCancel|requestRunCancellation)\([^()]*,\s*(?:t|translate)\(|recorder\??\.\w+\((?:t|translate)\(/.test(fs.readFileSync(file, "utf8")),
    );
    expect(inTheChosenLanguage.map((file) => path.relative(ROOT, file))).toEqual([]);
  }, PATIENCE);
});
