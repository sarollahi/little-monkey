/** Ready-made ways of answering. A chat has one or none; a persona, which the
 * user writes, is placed after it and so has the last word. */
export const ANSWER_STYLES = ["concise", "explanatory", "learning", "formal"] as const;
export type AnswerStyle = (typeof ANSWER_STYLES)[number];

export function asAnswerStyle(value: unknown): AnswerStyle | null {
  return ANSWER_STYLES.find((style) => style === value) ?? null;
}

const INSTRUCTIONS: Record<AnswerStyle, string> = {
  concise: [
    "Answer in as few words as the question allows, often one sentence.",
    "Give the result first. Leave out introductions, repetition, and closing remarks.",
    "Still name anything that failed, that you did not check, or that the user has to decide.",
  ].join(" "),
  explanatory: [
    "Do the task as usual, and help the user understand it.",
    "Explain why you chose this approach, what the alternatives were, and which patterns of this codebase it follows.",
    "Tie each explanation to the code at hand. Do not write general lessons.",
  ].join(" "),
  learning: [
    "Help the user learn by doing part of the work themselves.",
    "When you write code, leave one small part of 2 to 10 lines that carries a real decision, such as a rule, a formula, or how to handle an error.",
    "Mark the place with a TODO comment, keep the rest of the code working around it, then tell the user where it is, what it has to do, and what to consider, and stop there.",
    "Once they have written it, review it.",
    "If the task has no such part, or the user asks for all of it, do everything yourself and explain the main idea.",
    "For questions, lead the user to the answer with short steps instead of only stating it.",
  ].join(" "),
  formal: [
    "Write in a neutral, professional tone, in complete sentences.",
    "No slang, jokes, exclamation marks, or emoji.",
    "Use headings when the answer has several parts, so it can be passed on as it is.",
  ].join(" "),
};

/** The section of the system prompt for a chat's answer style. */
export function answerStyleSection(style: AnswerStyle): string {
  return [
    `## Answer style: ${style}`,
    "The user chose this style for your answers. It takes precedence over what is said above about how long answers should be. It changes how you write, never which tools or permissions you have or how carefully you check your work.",
    INSTRUCTIONS[style],
  ].join("\n");
}
