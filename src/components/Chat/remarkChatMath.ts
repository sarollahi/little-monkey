/**
 * Math the way chat models write it: `$x$`, `$$x$$`, `\(x\)` and `\[x\]`.
 *
 * `remark-math` knows the dollar forms but takes any two dollar signs for a
 * formula, which turns "from $5 to $10" into one. The bracket forms it does
 * not know, and Markdown reads them as escaped brackets. Both are settled in
 * the parser, where code spans, code blocks and lists are already understood.
 */
import remarkMath from "remark-math";

/* The parts of micromark's interface used here; its own types are not a
 * dependency of this app. Codes below -2 are line endings. */
type Code = number | null;
type State = (code: Code) => State | undefined;
interface Token { type: string }
interface Effects {
  enter(type: string): Token;
  exit(type: string): Token;
  consume(code: Code): void;
  attempt(construct: Construct, ok: State, nok: State): State;
  check(construct: Construct, ok: State, nok: State): State;
}
interface Context {
  previous: Code;
  interrupt?: boolean;
  events: [string, Token, unknown][];
  parser: { lazy: Record<number, boolean> };
  now(): { line: number };
  sliceSerialize(token: Token): string;
}
interface Construct {
  name?: string;
  partial?: boolean;
  concrete?: boolean;
  tokenize(this: Context, effects: Effects, ok: State, nok: State): State;
}
interface Extension { flow?: Record<number, Construct>; text?: Record<number, Construct> }

const DOLLAR = 36;
const BACKSLASH = 92;
const OPENING = { "(": 40, "[": 91 };
const CLOSING = { "(": 41, "[": 93 };

const isLineEnd = (code: Code): boolean => code === null || code < -2;
const isBlank = (code: Code): boolean => code === 32 || code === -2 || code === -1;
const isWordCharacter = (code: Code): boolean => code !== null && code > 0 && /[0-9A-Za-z]/.test(String.fromCharCode(code));

/** `$…$` is math only if it hugs its content and no word or price touches it. */
function unlessPrices(mathText: Construct): Construct {
  return {
    ...mathText,
    tokenize(effects, ok, nok) {
      const before = this.previous;
      return mathText.tokenize.call(this, effects, (after) => {
        const source = this.sliceSerialize(this.events[this.events.length - 1][1]);
        const isMath = source.startsWith("$$")
          || (!/^\$\s|\s\$$/.test(source) && !isWordCharacter(before) && !isWordCharacter(after));
        return isMath ? ok(after) : nok(after);
      }, nok);
    },
  };
}

/** `\(…\)` and `\[…\]` within a paragraph. */
const bracketText: Construct = {
  name: "bracketMathText",
  tokenize(effects, ok, nok) {
    let opening: Code;
    let closing: number;
    const start: State = (code) => {
      effects.enter("mathText");
      effects.enter("mathTextSequence");
      effects.consume(code);
      return open;
    };
    const open: State = (code) => {
      if (code !== OPENING["("] && code !== OPENING["["]) return nok(code);
      opening = code;
      closing = code === OPENING["("] ? CLOSING["("] : CLOSING["["];
      effects.consume(code);
      effects.exit("mathTextSequence");
      return between;
    };
    const between: State = (code) => {
      if (code === null) return nok(code);
      if (isLineEnd(code)) {
        effects.enter("lineEnding");
        effects.consume(code);
        effects.exit("lineEnding");
        return between;
      }
      if (code === BACKSLASH) {
        const token = effects.enter("mathTextSequence");
        effects.consume(code);
        return afterBackslash(token);
      }
      effects.enter("mathTextData");
      return data(code);
    };
    const data: State = (code) => {
      if (isLineEnd(code) || code === BACKSLASH) {
        effects.exit("mathTextData");
        return between(code);
      }
      effects.consume(code);
      return data;
    };
    const afterBackslash = (token: Token): State => (code) => {
      if (code === closing) {
        effects.consume(code);
        effects.exit("mathTextSequence");
        effects.exit("mathText");
        return ok;
      }
      // Formulas do not nest, so the one before was never closed. Reading on
      // from each of many such would take time that grows with their square.
      if (code === opening) return nok(code);
      // A command such as `\frac` or `\\`: content after all.
      token.type = "mathTextData";
      if (isLineEnd(code)) return data(code);
      effects.consume(code);
      return data;
    };
    return start;
  },
};

const nextLineBelongs: Construct = {
  partial: true,
  tokenize(effects, ok, nok) {
    return (code) => {
      if (code === null) return nok(code);
      effects.enter("lineEnding");
      effects.consume(code);
      effects.exit("lineEnding");
      return (next) => (this.parser.lazy[this.now().line] ? nok(next) : ok(next));
    };
  },
};

/** `\]` with nothing after it on its line. */
const bracketEnd: Construct = {
  partial: true,
  tokenize(effects, ok, nok) {
    return (backslash) => {
      effects.enter("mathFlowFence");
      effects.enter("mathFlowFenceSequence");
      effects.consume(backslash);
      return (code) => {
        if (code !== CLOSING["["]) return nok(code);
        effects.consume(code);
        effects.exit("mathFlowFenceSequence");
        return restIsBlank(effects, (end) => {
          effects.exit("mathFlowFence");
          return ok(end);
        }, nok);
      };
    };
  },
};

function restIsBlank(effects: Effects, ok: State, nok: State): State {
  const blank: State = (code) => {
    if (isBlank(code)) {
      effects.consume(code);
      return blank;
    }
    effects.exit("whitespace");
    return isLineEnd(code) ? ok(code) : nok(code);
  };
  return (code) => {
    if (isLineEnd(code)) return ok(code);
    if (!isBlank(code)) return nok(code);
    effects.enter("whitespace");
    return blank(code);
  };
}

/** A line with just `\[`, and everything up to a line that ends in `\]`. Like a
 * code block it may hold blank lines, and it runs on if it is never closed. */
const bracketFlow: Construct = {
  name: "bracketMathFlow",
  concrete: true,
  tokenize(effects, ok, nok) {
    const start: State = (code) => {
      effects.enter("mathFlow");
      effects.enter("mathFlowFence");
      effects.enter("mathFlowFenceSequence");
      effects.consume(code);
      return open;
    };
    const open: State = (code) => {
      if (code !== OPENING["["]) return nok(code);
      effects.consume(code);
      effects.exit("mathFlowFenceSequence");
      return restIsBlank(effects, (end) => {
        effects.exit("mathFlowFence");
        return this.interrupt ? ok(end) : lineEnd(end);
      }, nok);
    };
    const lineEnd: State = (code) => effects.check(nextLineBelongs, newLine, finish)(code);
    const newLine: State = (code) => {
      effects.enter("lineEnding");
      effects.consume(code);
      effects.exit("lineEnding");
      return content;
    };
    const content: State = (code) => {
      if (isLineEnd(code)) return lineEnd(code);
      if (code === BACKSLASH) return effects.attempt(bracketEnd, finish, command)(code);
      effects.enter("mathFlowValue");
      return value(code);
    };
    const value: State = (code) => {
      if (isLineEnd(code) || code === BACKSLASH) {
        effects.exit("mathFlowValue");
        return content(code);
      }
      effects.consume(code);
      return value;
    };
    const command: State = (code) => {
      effects.enter("mathFlowValue");
      effects.consume(code);
      return (next) => {
        if (isLineEnd(next)) return value(next);
        effects.consume(next);
        return value;
      };
    };
    const finish: State = (code) => {
      effects.exit("mathFlow");
      return ok(code);
    };
    return start;
  },
};

interface Node {
  type: string;
  value?: string;
  children?: Node[];
  position?: { start: { offset?: number } };
  data?: { hProperties?: { className?: string[] } };
}

/** Marks inline math that stands on its own as a displayed formula. */
function markDisplayed(node: Node, source: string): void {
  const parts = node.children?.filter((child) => child.type !== "text" || child.value?.trim()) ?? [];
  for (const child of parts) {
    if (child.type === "inlineMath" && child.data?.hProperties) {
      const opening = source.substr(child.position?.start.offset ?? 0, 2);
      if (opening === "\\[" || (opening === "$$" && node.type === "paragraph" && parts.length === 1)) {
        child.data.hProperties.className = ["language-math", "math-display"];
      }
    }
    markDisplayed(child, source);
  }
}

export default function remarkChatMath(this: unknown) {
  remarkMath.call(this as ThisParameterType<typeof remarkMath>);
  const { micromarkExtensions } = (this as { data(): { micromarkExtensions: Extension[] } }).data();
  const dollars = micromarkExtensions.pop() as Required<Extension>;
  micromarkExtensions.push({
    flow: { ...dollars.flow, [BACKSLASH]: bracketFlow },
    text: { [DOLLAR]: unlessPrices(dollars.text[DOLLAR]), [BACKSLASH]: bracketText },
  });
  return (tree: Node, file: unknown) => markDisplayed(tree, String(file));
}
