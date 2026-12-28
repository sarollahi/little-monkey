/**
 * Questions the agent asks in its reply, which the chat shows as a card.
 *
 * They are a fenced block in the reply's own text rather than a tool call. The
 * turn simply ends with them, so nothing is left waiting; the next turn sees
 * what was asked, because a finished turn is remembered as its text; and a
 * client that knows nothing of cards still shows something readable:
 *
 *     ```question
 *     Which database should I use?
 *     - SQLite: one file, no server
 *     - Postgres: handles many writers
 *     ```
 */
import type { ChatSession } from "../store/sessionStore";
import { textContent } from "./llamaClient";

export interface QuestionOption {
  label: string;
  description: string;
}

export interface Question {
  text: string;
  multiple: boolean;
  options: QuestionOption[];
}

export const QUESTION_FENCE = "question";

/** What the agent is told, in chats where somebody is there to answer. */
export const QUESTION_GUIDANCE =
  "When you need the user to choose before you can go on, end your reply with one fenced code block tagged question, then stop. Write the question on its own line and 2 to 5 options below it, each as \"- Short label: what it means\", the one you recommend first. Use \"- [ ] \" instead of \"- \" if several can be chosen, and a blank line between questions. Ask only what you cannot find out yourself.";

const MAX_QUESTIONS = 6;
const MAX_OPTIONS = 10;
const OPTION = /^\s*[-*]\s+(\[[ xX]?\]\s*)?(\S.*)$/;
const FENCE = /(?:^|\n) {0,3}```question[ \t]*\n([^]*?)(?:\n {0,3}```|$)/g;

function parseOption(text: string): QuestionOption {
  const plain = text.replace(/\*\*/g, "").trim();
  const colon = plain.search(/:\s/);
  return colon > 0
    ? { label: plain.slice(0, colon).trim(), description: plain.slice(colon + 1).trim() }
    : { label: plain, description: "" };
}

/** The questions in a `question` block's body, or null if it is not one, in
 * which case it is shown as the text it is. */
export function parseQuestions(body: string): Question[] | null {
  const questions: Question[] = [];
  let current: Question | null = null;
  for (const line of body.split("\n")) {
    if (!line.trim()) continue;
    const option = OPTION.exec(line);
    if (option) {
      if (!current) return null;
      current.multiple ||= option[1] !== undefined;
      current.options.push(parseOption(option[2]));
    } else if (current && current.options.length === 0) {
      current.text += ` ${line.trim()}`;
    } else {
      current = { text: line.trim(), multiple: false, options: [] };
      questions.push(current);
    }
  }
  const valid = questions.length > 0
    && questions.length <= MAX_QUESTIONS
    && questions.every(({ options }) => options.length >= 2 && options.length <= MAX_OPTIONS);
  return valid ? questions : null;
}

/** Whether a reply asks something the user can answer with a card. */
export function asksQuestion(reply: string): boolean {
  if (!reply.includes("```question")) return false;
  return [...reply.matchAll(FENCE)].some((match) => parseQuestions(match[1]) !== null);
}

/** Whether a chat's last word is a question that has not been answered. */
export function awaitsAnswer(session: Pick<ChatSession, "messages">): boolean {
  for (let i = session.messages.length - 1; i >= 0; i -= 1) {
    const message = session.messages[i];
    if (message.role === "system") continue;
    return message.role === "assistant" && asksQuestion(textContent(message.content));
  }
  return false;
}

/**
 * The user's choices as an ordinary message. Each question is quoted above its
 * answer. The quote mark also keeps the message from starting with a slash:
 * the question is the model's text and must not be able to run a command.
 */
export function formatAnswers(questions: readonly Question[], chosen: readonly (readonly number[])[]): string {
  return questions
    .map((question, i) => `> ${question.text}\n${chosen[i].map((option) => question.options[option].label).join(", ")}`)
    .join("\n\n");
}

/** Which options a later message chose, to mark them on an answered card. */
export function chosenIn(answer: string, question: Question): number[] {
  const lines = answer.split("\n");
  const at = lines.indexOf(`> ${question.text}`);
  if (at === -1) return [];
  const reply = lines[at + 1] ?? "";
  const whole = question.options.findIndex(({ label }) => label === reply);
  if (whole !== -1) return [whole];
  const labels = reply.split(", ");
  return question.options.flatMap(({ label }, i) => (labels.includes(label) ? [i] : []));
}
