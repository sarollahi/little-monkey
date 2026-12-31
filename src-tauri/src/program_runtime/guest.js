// Runs inside QuickJS, in front of the model's program. It evaluates to the one
// function that the runner calls. A program may change the built-ins that are used
// here. That can only break the program: the runner trusts nothing that comes out
// and checks every call itself.
(function () {
  const { stringify, parse } = JSON;
  const waiting = Object.create(null);
  const logs = [];
  let queue = [];
  let ended = null;
  let lastId = 0;

  const json = (value, what) => {
    const text = stringify(value, (_key, entry) => {
      if (entry instanceof Map || entry instanceof Set) {
        throw new TypeError(`${what} must be JSON data: turn the ${entry instanceof Map ? "Map" : "Set"} into an array or an object first`);
      }
      if (typeof entry === "number" && !Number.isFinite(entry)) {
        throw new TypeError(`${what} must be JSON data: ${entry} is not a JSON number`);
      }
      return entry;
    });
    if (text === undefined) throw new TypeError(`${what} must be JSON data`);
    return text;
  };

  const log = (...parts) => {
    logs.push(parts.map((part) => {
      if (typeof part === "string") return part;
      if (part instanceof Error) return `${part.name}: ${part.message}`;
      try {
        return json(part, "A logged value");
      } catch {
        return String(part);
      }
    }).join(" "));
  };
  const console = Object.freeze({ log, info: log, warn: log, error: log, debug: log });

  // The lines that `start` puts in front of the program.
  const linesBefore = 3;
  const describe = (error, position = /\(<input>:(\d+)/) => {
    if (error instanceof Error) {
      const line = Number(position.exec(error.stack)?.[1]) - linesBefore;
      return { name: String(error.name), message: String(error.message), tool: error.tool ?? null, line: line > 0 ? line : null };
    }
    let message;
    try {
      message = typeof error === "string" ? error : json(error, "A thrown value");
    } catch {
      message = String(error);
    }
    return { name: "Error", message, tool: null, line: null };
  };

  const toolbox = (names) => {
    const tools = Object.create(null);
    for (const name of names) {
      tools[name] = async (args = {}) => {
        if (args === null || typeof args !== "object" || Array.isArray(args)) {
          throw new TypeError(`${name} takes one object with its arguments`);
        }
        const text = json(args, `The arguments of ${name}`);
        const id = ++lastId;
        return new Promise((resolve, reject) => {
          waiting[id] = { name, resolve, reject };
          queue.push([id, name, text]);
        });
      };
    }
    return Object.freeze(tools);
  };

  const does = {
    start(names, source) {
      let program;
      try {
        program = Function("tools", "console", `"use strict"; return (async () => {\n${source}\n})();`);
      } catch (error) {
        throw describe(error, /at <input>:(\d+)/);
      }
      program(toolbox(names), console)
        .then((value) => (value === undefined ? null : json(value, "The returned value")))
        .then(
          (value) => { ended = { value }; },
          (error) => { ended = { error: describe(error) }; },
        );
    },
    take() {
      const calls = queue;
      queue = [];
      return calls;
    },
    settle(id, succeeded, result) {
      const call = waiting[id];
      if (!call) return;
      delete waiting[id];
      if (succeeded) return call.resolve(result);
      const error = new Error(result);
      error.tool = call.name;
      call.reject(error);
    },
    end: () => ended,
    logs: () => logs,
  };
  return (request) => {
    const [what, ...values] = parse(request);
    return stringify(does[what](...values) ?? null);
  };
})()
