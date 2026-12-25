import { describe, expect, it } from "vitest";
import { asksQuestion, awaitsAnswer, chosenIn, formatAnswers, parseQuestions } from "./questions";
import { parseBuiltInSlashCommand } from "./slashCommands";

const DATABASE = "Which database?\n- SQLite: one file, no server\n- Postgres: many writers";
const fenced = (body: string) => `Two ways to go.\n\n\`\`\`question\n${body}\n\`\`\``;

describe("parseQuestions", () => {
  it("reads a question and its options", () => {
    expect(parseQuestions(DATABASE)).toEqual([{
      text: "Which database?",
      multiple: false,
      options: [
        { label: "SQLite", description: "one file, no server" },
        { label: "Postgres", description: "many writers" },
      ],
    }]);
  });

  it("reads several questions, with or without a blank line, and checkboxes", () => {
    const questions = parseQuestions(`${DATABASE}\nWhich extras?\n- [ ] **Backups**: nightly\n- [ ] Metrics`);
    expect(questions?.map(({ text, multiple }) => [text, multiple])).toEqual([["Which database?", false], ["Which extras?", true]]);
    expect(questions?.[1].options).toEqual([{ label: "Backups", description: "nightly" }, { label: "Metrics", description: "" }]);
  });

  it("keeps a colon that is part of a label", () => {
    expect(parseQuestions("Port?\n- localhost:8080\n- localhost:9090: free")?.[0].options).toEqual([
      { label: "localhost:8080", description: "" },
      { label: "localhost:9090", description: "free" },
    ]);
  });

  it.each([["nothing", ""], ["no options", "What now?"], ["one option", "Sure?\n- Yes"], ["no question", "- a\n- b"]])(
    "refuses a block with %s", (_what, body) => expect(parseQuestions(body)).toBeNull(),
  );
});

describe("waiting for an answer", () => {
  it("is over once the user says anything", () => {
    const asked = { role: "assistant" as const, content: fenced(DATABASE) };
    expect(awaitsAnswer({ messages: [{ role: "user", content: "hi" }, asked, { role: "system", content: "note" }] })).toBe(true);
    expect(awaitsAnswer({ messages: [asked, { role: "user", content: "neither" }] })).toBe(false);
  });

  it("does not mistake other text for a question", () => {
    expect(asksQuestion("Use a ```question block.")).toBe(false);
    expect(asksQuestion(fenced("just text"))).toBe(false);
  });
});

describe("answers", () => {
  const questions = parseQuestions(`${DATABASE}\n\nExtras?\n- [ ] Backups\n- [ ] Metrics`)!;

  it("quote the question, and are found again on the answered card", () => {
    const message = formatAnswers(questions, [[1], [0, 1]]);
    expect(message).toBe("> Which database?\nPostgres\n\n> Extras?\nBackups, Metrics");
    expect(questions.map((question) => chosenIn(message, question))).toEqual([[1], [0, 1]]);
    expect(chosenIn("Postgres please", questions[0])).toEqual([]);
  });

  it("find a label that has a comma in it", () => {
    const [question] = parseQuestions("Style?\n- Tabs, wide\n- Spaces")!;
    expect(chosenIn(formatAnswers([question], [[0]]), question)).toEqual([0]);
  });

  it("cannot run a command, whatever the model wrote", () => {
    const [question] = parseQuestions("/new\n- /stop\n- b")!;
    expect(parseBuiltInSlashCommand(formatAnswers([question], [[0]]))).toBeNull();
  });
});
