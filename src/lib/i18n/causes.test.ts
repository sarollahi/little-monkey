import { afterEach, describe, expect, it } from "vitest";
import * as fs from "node:fs";
import * as path from "node:path";
import { fileURLToPath } from "node:url";

import { useLocaleStore } from "../../store/localeStore";
import { CAUSE_KEYS, causeOf } from "./causes";
import { en } from "./locales/enAll";
import { loadLocaleTranslations, shownError, translate } from "./index";

const SRC = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

afterEach(() => useLocaleStore.setState({ locale: "en-US" }));

describe("the cause of an error", () => {
  it.each([
    ["error sending request for url (https://api.example.com/v1/models)", "noConnection"],
    ["Failed to reach Ollama: error sending request for url (http://127.0.0.1:11434/api/tags)", "ollamaNotRunning"],
    ["tcp connect error: Connection refused (os error 111)", "nothingAnswers"],
    ["Failed to write '/srv/a.txt': No space left on device (os error 28)", "diskFull"],
    ["Failed to write '/srv/a.txt': Permission denied (os error 13)", "noPermission"],
    ["Failed to write '/srv/a.txt': Der Datenträger ist voll", "notSaved"],
    ["Failed to read 'C:\\a.txt': The system cannot find the file specified. (os error 2)", "fileMissing"],
    ["Couldn't list models (401 Unauthorized): invalid api key", "keyRefused"],
    ["HTTP 429: slow down", "tooManyRequests"],
    ["You exceeded your current quota, please check your plan and billing details.", "noCredit"],
    ["Command timed out after 30 seconds", "timedOut"],
    ["Command cancelled by the user", "cancelled"],
    ["user@host: Permission denied (publickey).", "loginRefused"],
    ["Error: Path '../x' escapes the workspace root and is not allowed", "outsideWorkspace"],
    ["Error: Unknown provider 'x'", "notFound"],
    ["No workspace folder is open. Open a folder first.", "noWorkspace"],
  ])("recognises %s", (text, cause) => {
    expect(causeOf(text)).toBe(`ErrorCause.${cause}`);
  });

  it.each(["", "null", "The guest said no", "Compiled 401 files", "It works with version 5.0.2"])(
    "says nothing about %j",
    (text) => expect(causeOf(text)).toBeNull(),
  );

  it("does not look for a cause in the log behind an error", () => {
    expect(causeOf(`The build stopped here\n${"step done\n".repeat(60)}permission denied`)).toBeNull();
  });

  it("has a text for every cause, and no text without one", () => {
    const texts = Object.keys(en).filter((key) => key.startsWith("ErrorCause.") && key !== "ErrorCause.withDetails");
    expect([...CAUSE_KEYS].sort()).toEqual(texts.sort());
  });
});

describe("an error on the screen", () => {
  const refused = "Failed to write '/srv/a.txt': Permission denied (os error 13)";

  it("stays as it is in English", () => {
    expect(shownError(refused)).toBe(refused);
    expect(translate("PlanCard.approveFailed", { error: refused })).toBe(`Approve failed: ${refused}`);
  });

  it("says why in the chosen language and keeps the original text", async () => {
    await loadLocaleTranslations("de-DE");
    useLocaleStore.setState({ locale: "de-DE" });
    expect(shownError(refused)).toBe(`Das System lässt das nicht zu. (${refused})`);
    expect(translate("PlanCard.approveFailed", { error: refused })).toContain(`Das System lässt das nicht zu. (${refused})`);
  });

  it("is explained once, however often it passes", async () => {
    await loadLocaleTranslations("ja-JP");
    useLocaleStore.setState({ locale: "ja-JP" });
    const once = shownError(refused);
    expect(once).not.toBe(refused);
    expect(shownError(once)).toBe(once);
    expect(translate("PlanCard.approveFailed", { error: once }).split(refused)).toHaveLength(2);
  });

  it("leaves alone what is no error, no text, or not recognised", async () => {
    await loadLocaleTranslations("fr-FR");
    useLocaleStore.setState({ locale: "fr-FR" });
    expect(shownError("The guest said no")).toBe("The guest said no");
    expect(shownError(null)).toBeNull();
    expect(translate("ChatWindow.suggestedMessage", { message: "permission denied" })).toContain("permission denied  ");
  });

  // `{error}` between tags would show the English text alone in every language.
  it("goes through shownError everywhere", () => {
    const bare = /(?:>|^\s*)\{\s*(?:[\w?!]+\.)*\w*(?:[eE]rror|[pP]roblem|[fF]ailure)(?:Message|Text)?\s*\}(?:\s*<|\s*$)/;
    const found: string[] = [];
    const look = (dir: string) => {
      for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
        const full = path.join(dir, entry.name);
        if (entry.isDirectory()) look(full);
        else if (/(?<!\.test)\.tsx$/.test(entry.name))
          fs.readFileSync(full, "utf8").split("\n").forEach((line, index) => {
            if (bare.test(line)) found.push(`${path.relative(SRC, full)}:${index + 1}: ${line.trim()}`);
          });
      }
    };
    look(path.join(SRC, "components"));
    expect(found).toEqual([]);
  });
});
