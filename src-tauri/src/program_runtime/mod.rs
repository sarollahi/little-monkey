//! Runs one short JavaScript program that a model wrote, for `run_program`.
//!
//! A program can do two things: compute, and ask for a tool. It asks by handing
//! out a [`ToolCall`]; whoever runs the program decides whether that call may
//! happen, makes it the usual way and gives back the result. Nothing in here
//! touches a file, a socket, a process, the environment or a secret, and there is
//! no import that could.
//!
//! The program is text that anything the model has read may have shaped, so it
//! must not reach the memory of this process, which holds API keys. QuickJS is
//! therefore not linked in. It is the WebAssembly build that the app's window
//! already uses, and it runs in Wasmtime with a memory of its own.
//!
//! On macOS, Wasmtime interprets it (Pulley) instead of making machine code of
//! it. A signed Mac app may not turn memory that it has written into code unless
//! it has a further entitlement, which would weaken the whole app. Interpreting is
//! 30 to 40 times slower, which only shows in programs that compute a lot. What a
//! program may use is counted in instructions and not in seconds, so the same
//! programs succeed on every system.
//!
//! `quickjs.wasm` is `emscripten-module.wasm` of the npm package
//! `@jitl/quickjs-wasmfile-release-sync`, unchanged (licence:
//! `licenses/quickjs-emscripten-MIT.txt`). Its functions have one- and two-letter
//! names, which the package's `emscripten-module.mjs` explains; [`Guest::new`]
//! has those that are used here. `src/lib/programmaticQuickJsFile.test.ts` fails
//! when the package and this copy are no longer the same.

use std::sync::LazyLock;

use serde_json::{json, Value};
use wasmtime::{
    Caller, Config, Engine, ExternType, Linker, Memory, MemoryType, Module, OptLevel, Store,
    StoreLimits, StoreLimitsBuilder, Trap, TypedFunc, Val,
};

const QUICKJS: &[u8] = include_bytes!("quickjs.wasm");
const GUEST: &str = include_str!("guest.js");

pub const MAX_SOURCE_BYTES: usize = 64 * 1024;
/// How many tool calls one program may make.
pub const MAX_CALLS: usize = 32;
pub const MAX_ARGUMENT_BYTES: usize = 64 * 1024;
/// What a program returns goes into the model's context window.
pub const MAX_RETURN_BYTES: usize = 64 * 1024;
/// One tool result that a program works on. It stays out of the context window,
/// so it may be far larger than what a model is shown.
pub const MAX_RESULT_BYTES: usize = 2 * 1024 * 1024;
const MAX_LOG_BYTES: usize = 16 * 1024;
const MAX_MESSAGE_CHARS: usize = 2_000;

/// What JavaScript values may use, and what the whole instance may.
const HEAP_BYTES: i32 = 64 * 1024 * 1024;
const MEMORY_BYTES: usize = 96 * 1024 * 1024;
const WASM_PAGE: u64 = 64 * 1024;
/// The size that the module was linked for.
const FIRST_PAGES: u32 = 256;
const LAST_PAGES: u32 = 32_768;
const STACK_BYTES: i32 = 256 * 1024;
/// WebAssembly instructions for everything a program computes. Waiting for a tool
/// or for the user's approval uses none, so a slow answer never ends a program. It
/// is about one second as machine code and half a minute when interpreted.
const FUEL: u64 = 4_000_000_000;

/// A tool that the program wants to use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCall {
    pub id: u64,
    pub tool: String,
    /// A JSON object.
    pub arguments: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Progress {
    /// The program waits for these. Each needs a [`Program::settle`].
    Calls(Vec<ToolCall>),
    Returned(Value),
}

/// Why a program did not return anything, in words for the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: FailureKind,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// The source is not a program.
    Source,
    /// The program threw.
    Exception,
    /// It used up what a program may use.
    Limit,
    /// The engine itself failed.
    Engine,
}

impl FailureKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Source => "invalid_source",
            Self::Exception => "exception",
            Self::Limit => "limit",
            Self::Engine => "engine",
        }
    }
}

fn failure(kind: FailureKind, message: impl Into<String>) -> Failure {
    let message: String = message.into();
    let message = match message.char_indices().nth(MAX_MESSAGE_CHARS) {
        Some((end, _)) => format!("{}…", &message[..end]),
        None => message,
    };
    Failure { kind, message }
}

fn engine_failure(error: impl std::fmt::Display) -> Failure {
    failure(
        FailureKind::Engine,
        format!("The program could not be run: {error}"),
    )
}

type Prepared = Result<(Engine, Module), String>;

/// QuickJS, prepared once per process, when the first program runs. That takes
/// about a second.
static ENGINE: LazyLock<Prepared> = LazyLock::new(|| prepare(cfg!(target_os = "macos")));

fn prepare(interpreted: bool) -> Prepared {
    let mut config = Config::new();
    config.consume_fuel(true);
    config.cranelift_opt_level(OptLevel::Speed);
    if interpreted {
        config
            .target(if cfg!(target_pointer_width = "64") {
                "pulley64"
            } else {
                "pulley32"
            })
            .map_err(|error| error.to_string())?;
    }
    let engine = Engine::new(&config).map_err(|error| error.to_string())?;
    let module = Module::new(&engine, QUICKJS).map_err(|error| error.to_string())?;
    Ok((engine, module))
}

type Wasm<T> = Result<T, wasmtime::Error>;

/// One QuickJS with the functions of `quickjs.wasm` that are used here.
struct Guest {
    store: Store<StoreLimits>,
    memory: Memory,
    malloc: TypedFunc<i32, i32>,
    free: TypedFunc<i32, ()>,
    new_string: TypedFunc<(i32, i32), i32>,
    get_string: TypedFunc<(i32, i32), i32>,
    free_string: TypedFunc<(i32, i32), ()>,
    free_value: TypedFunc<(i32, i32), ()>,
    job_pending: TypedFunc<i32, i32>,
    run_jobs: TypedFunc<(i32, i32, i32), i32>,
    call: TypedFunc<(i32, i32, i32, i32, i32), i32>,
    exception: TypedFunc<(i32, i32), i32>,
    dump: TypedFunc<(i32, i32), i32>,
    undefined: i32,
    runtime: i32,
    context: i32,
    /// The function that `guest.js` evaluates to.
    entry: i32,
}

impl Guest {
    fn new(engine: &Engine, module: &Module, fuel: u64) -> Wasm<Self> {
        let limits = StoreLimitsBuilder::new()
            .memory_size(MEMORY_BYTES)
            .instances(1)
            .memories(1)
            .build();
        let mut store = Store::new(engine, limits);
        store.limiter(|limits| limits);
        store.set_fuel(fuel)?;
        let memory = Memory::new(&mut store, MemoryType::new(FIRST_PAGES, Some(LAST_PAGES)))?;
        let instance =
            imports(engine, module, &mut store, memory)?.instantiate(&mut store, module)?;

        // The constructors of the C code, then a runtime and a context.
        instance
            .get_typed_func::<(), ()>(&mut store, "u")?
            .call(&mut store, ())?;
        let runtime = instance
            .get_typed_func::<(), i32>(&mut store, "K")?
            .call(&mut store, ())?;
        for (set_limit, limit) in [("y", HEAP_BYTES), ("D", STACK_BYTES)] {
            instance
                .get_typed_func::<(i32, i32), ()>(&mut store, set_limit)?
                .call(&mut store, (runtime, limit))?;
        }
        let context = instance
            .get_typed_func::<(i32, i32), i32>(&mut store, "N")?
            .call(&mut store, (runtime, 0))?;
        let undefined = instance
            .get_typed_func::<(), i32>(&mut store, "E")?
            .call(&mut store, ())?;
        let evaluate =
            instance.get_typed_func::<(i32, i32, i32, i32, i32, i32), i32>(&mut store, "pa")?;

        let mut guest = Self {
            malloc: instance.get_typed_func(&mut store, "v")?,
            free: instance.get_typed_func(&mut store, "M")?,
            new_string: instance.get_typed_func(&mut store, "_")?,
            get_string: instance.get_typed_func(&mut store, "$")?,
            free_string: instance.get_typed_func(&mut store, "S")?,
            free_value: instance.get_typed_func(&mut store, "P")?,
            job_pending: instance.get_typed_func(&mut store, "fa")?,
            run_jobs: instance.get_typed_func(&mut store, "ga")?,
            call: instance.get_typed_func(&mut store, "ma")?,
            exception: instance.get_typed_func(&mut store, "na")?,
            dump: instance.get_typed_func(&mut store, "oa")?,
            store,
            memory,
            undefined,
            runtime,
            context,
            entry: 0,
        };
        let source = guest.write_text(GUEST)?;
        let name = guest.write_text("guest.js")?;
        let length = i32::try_from(GUEST.len())?;
        guest.entry = evaluate.call(&mut guest.store, (context, source, length, name, 0, 0))?;
        if let Err(error) = guest.thrown(guest.entry)? {
            wasmtime::bail!("the guest script failed: {error}");
        }
        guest.free.call(&mut guest.store, source)?;
        guest.free.call(&mut guest.store, name)?;
        Ok(guest)
    }

    /// Text as a C string. It must not contain a NUL; JSON never does.
    fn write_text(&mut self, text: &str) -> Wasm<i32> {
        let size = i32::try_from(text.len() + 1)?;
        let at = self.malloc.call(&mut self.store, size)?;
        if at == 0 {
            wasmtime::bail!("{OUT_OF_MEMORY}");
        }
        let start = at as u32 as usize;
        self.memory.write(&mut self.store, start, text.as_bytes())?;
        self.memory
            .write(&mut self.store, start + text.len(), &[0])?;
        Ok(at)
    }

    fn read_text(&mut self, at: i32) -> Wasm<String> {
        let memory = self.memory.data(&self.store);
        let bytes = memory.get(at as u32 as usize..).unwrap_or_default();
        let Some(end) = bytes.iter().position(|byte| *byte == 0).filter(|_| at != 0) else {
            wasmtime::bail!("{OUT_OF_MEMORY}");
        };
        // A lone half of a surrogate pair is valid in JavaScript and not in UTF-8.
        Ok(String::from_utf8_lossy(&bytes[..end]).into_owned())
    }

    /// What `value` is if it stands for a thrown exception.
    fn thrown(&mut self, value: i32) -> Wasm<Result<(), Value>> {
        let exception = self
            .exception
            .call(&mut self.store, (self.context, value))?;
        if exception == 0 {
            return Ok(Ok(()));
        }
        let text = self.dump.call(&mut self.store, (self.context, exception))?;
        let text = self.read_text(text)?;
        Ok(Err(
            serde_json::from_str(&text).unwrap_or(Value::String(text))
        ))
    }

    /// Calls `guest.js` with `[what, ...values]`.
    fn ask(&mut self, request: &Value) -> Wasm<Result<Value, Value>> {
        let context = self.context;
        let text = self.write_text(&request.to_string())?;
        let argument = self.new_string.call(&mut self.store, (context, text))?;
        self.free.call(&mut self.store, text)?;
        let arguments = self.malloc.call(&mut self.store, 4)?;
        self.memory.write(
            &mut self.store,
            arguments as u32 as usize,
            &argument.to_le_bytes(),
        )?;
        let result = self.call.call(
            &mut self.store,
            (context, self.entry, self.undefined, 1, arguments),
        )?;
        self.free.call(&mut self.store, arguments)?;
        self.free_value.call(&mut self.store, (context, argument))?;
        if let Err(error) = self.thrown(result)? {
            return Ok(Err(error));
        }
        let text = self.get_string.call(&mut self.store, (context, result))?;
        let answer = self.read_text(text)?;
        self.free_string.call(&mut self.store, (context, text))?;
        self.free_value.call(&mut self.store, (context, result))?;
        Ok(Ok(serde_json::from_str(&answer)?))
    }

    /// Runs what can run until everything waits for something.
    fn run_until_idle(&mut self) -> Wasm<()> {
        let last_context = self.malloc.call(&mut self.store, 4)?;
        while self.job_pending.call(&mut self.store, self.runtime)? != 0 {
            let done = self
                .run_jobs
                .call(&mut self.store, (self.runtime, 256, last_context))?;
            self.free_value
                .call(&mut self.store, (self.context, done))?;
        }
        self.free.call(&mut self.store, last_context)
    }
}

const OUT_OF_MEMORY: &str = "out of memory";
/// `EBADF` in WASI.
const BAD_FILE: i32 = 8;

/// What the C library of QuickJS asks its surroundings for. The clock is the only
/// thing it really gets. There is no time zone (UTC), no environment variable, no
/// file and no output, and nothing that would load a module or call the host.
fn imports(
    engine: &Engine,
    module: &Module,
    store: &mut Store<StoreLimits>,
    memory: Memory,
) -> Wasm<Linker<StoreLimits>> {
    let mut linker = Linker::new(engine);
    linker.define(&mut *store, "a", "a", memory)?;
    linker.func_wrap("a", "p", || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |since| since.as_millis() as f64)
    })?;
    // `localtime_r`: the fields of a C `struct tm`.
    linker.func_wrap(
        "a",
        "m",
        move |mut caller: Caller<'_, StoreLimits>, seconds: i64, at: i32| {
            use chrono::{Datelike, Timelike};
            let time = chrono::DateTime::from_timestamp(seconds, 0).unwrap_or_default();
            let fields = [
                time.second() as i32,
                time.minute() as i32,
                time.hour() as i32,
                time.day() as i32,
                time.month0() as i32,
                time.year() - 1900,
                time.weekday().num_days_from_sunday() as i32,
                time.ordinal0() as i32,
                0,
                0,
            ];
            let bytes: Vec<u8> = fields
                .iter()
                .flat_map(|field| field.to_le_bytes())
                .collect();
            memory.write(&mut caller, at as u32 as usize, &bytes)?;
            Wasm::Ok(())
        },
    )?;
    linker.func_wrap(
        "a",
        "k",
        move |mut caller: Caller<'_, StoreLimits>, wanted: i32| {
            let wanted = u64::from(wanted as u32).div_ceil(WASM_PAGE);
            let more = wanted.saturating_sub(memory.size(&caller));
            i32::from(memory.grow(&mut caller, more).is_ok())
        },
    )?;
    for (name, what) in [
        ("b", "an assertion failed"),
        ("q", "it aborted"),
        ("r", "it exited"),
    ] {
        let import = module.imports().find(|import| import.name() == name);
        if let Some(ExternType::Func(ty)) = import.map(|import| import.ty()) {
            linker.func_new("a", name, ty, move |_, _, _| wasmtime::bail!("{what}"))?;
        }
    }
    // No environment variables: zero of them, with zero bytes.
    linker.func_wrap(
        "a",
        "f",
        move |mut caller: Caller<'_, StoreLimits>, count: i32, size: i32| {
            memory.write(&mut caller, count as u32 as usize, &[0; 4])?;
            memory.write(&mut caller, size as u32 as usize, &[0; 4])?;
            Wasm::Ok(0i32)
        },
    )?;
    // Everything else does nothing. Writing, closing and seeking (`c`, `d`, `o`)
    // say that there is no such file; the rest answers 0.
    for import in module.imports() {
        let ExternType::Func(ty) = import.ty() else {
            continue;
        };
        if linker
            .get(&mut *store, import.module(), import.name())
            .is_ok()
        {
            continue;
        }
        let answer = match import.name() {
            "c" | "d" | "o" => BAD_FILE,
            _ => 0,
        };
        linker.func_new(import.module(), import.name(), ty, move |_, _, results| {
            // The module's own imports return an i32 or nothing here.
            results.fill(Val::I32(answer));
            Ok(())
        })?;
    }
    Ok(linker)
}

/// A program that is running, or waiting for its tools.
pub struct Program {
    guest: Guest,
    tools: Vec<String>,
    calls: usize,
}

impl Program {
    /// `tools` are the names that the program finds in its `tools` object.
    ///
    /// Like [`resume`](Self::resume), this computes until the program waits or
    /// ends, so it does not belong on a thread that others are waiting for.
    pub fn start(source: &str, tools: &[String]) -> Result<Self, Failure> {
        Self::start_on(&ENGINE, source, tools, FUEL)
    }

    fn start_on(
        prepared: &Prepared,
        source: &str,
        tools: &[String],
        fuel: u64,
    ) -> Result<Self, Failure> {
        if source.trim().is_empty() || source.len() > MAX_SOURCE_BYTES {
            return Err(failure(
                FailureKind::Source,
                format!("A program has between 1 and {MAX_SOURCE_BYTES} bytes."),
            ));
        }
        let (engine, module) = prepared.as_ref().map_err(engine_failure)?;
        let guest = Guest::new(engine, module, fuel).map_err(engine_failure)?;
        let mut program = Self {
            guest,
            tools: tools.to_vec(),
            calls: 0,
        };
        program
            .ask(&json!(["start", tools, source]))
            .map_err(|error| match error.kind {
                FailureKind::Exception => failure(FailureKind::Source, error.message),
                _ => error,
            })?;
        Ok(program)
    }

    fn ask(&mut self, request: &Value) -> Result<Value, Failure> {
        self.guest
            .ask(request)
            .map_err(stopped)?
            .map_err(|thrown| failure(FailureKind::Exception, in_words(&thrown)))
    }

    /// Goes on until the program waits for tools or ends.
    ///
    /// Calls come first even if the program has ended: one that forgot an `await`
    /// asked for them all the same.
    pub fn resume(&mut self) -> Result<Progress, Failure> {
        self.guest.run_until_idle().map_err(stopped)?;
        let calls = self.ask(&json!(["take"]))?;
        let calls: Vec<ToolCall> = calls
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|call| {
                Some(ToolCall {
                    id: call.get(0)?.as_u64()?,
                    tool: call.get(1)?.as_str()?.to_string(),
                    arguments: call.get(2)?.as_str()?.to_string(),
                })
            })
            .collect();
        if !calls.is_empty() {
            self.calls += calls.len();
            if self.calls > MAX_CALLS {
                return Err(failure(
                    FailureKind::Limit,
                    format!("A program may make {MAX_CALLS} tool calls. Split the work over several programs."),
                ));
            }
            if let Some(call) = calls
                .iter()
                .find(|call| call.arguments.len() > MAX_ARGUMENT_BYTES)
            {
                return Err(failure(
                    FailureKind::Limit,
                    format!(
                        "The arguments of {} have more than {MAX_ARGUMENT_BYTES} bytes.",
                        call.tool
                    ),
                ));
            }
            // `tools` has only these, but a program can change what `guest.js` runs on.
            if let Some(call) = calls.iter().find(|call| !self.tools.contains(&call.tool)) {
                return Err(failure(
                    FailureKind::Exception,
                    format!("There is no tool {} for programs.", call.tool),
                ));
            }
            return Ok(Progress::Calls(calls));
        }
        let end = self.ask(&json!(["end"]))?;
        if let Some(error) = end.get("error") {
            return Err(failure(FailureKind::Exception, in_words(error)));
        }
        let Some(value) = end.get("value") else {
            return Err(failure(
                FailureKind::Exception,
                "The program waits for something that never happens. Only tools can be waited for.",
            ));
        };
        let text = value.as_str().unwrap_or("null");
        if text.len() > MAX_RETURN_BYTES {
            return Err(failure(
                FailureKind::Limit,
                format!(
                    "The program returned {} bytes; at most {MAX_RETURN_BYTES} are allowed. Return only what you need.",
                    text.len()
                ),
            ));
        }
        serde_json::from_str(text)
            .map(Progress::Returned)
            .map_err(engine_failure)
    }

    /// Hands over what became of a call: its result, or what went wrong.
    pub fn settle(&mut self, id: u64, result: Result<&Value, &str>) -> Result<(), Failure> {
        let request = match result {
            Ok(value) => {
                let size = value.to_string().len();
                if size > MAX_RESULT_BYTES {
                    let error = format!("The result has {size} bytes; a program can take {MAX_RESULT_BYTES}. Ask for a part of it.");
                    json!(["settle", id, false, error])
                } else {
                    json!(["settle", id, true, value])
                }
            }
            Err(error) => json!(["settle", id, false, error]),
        };
        self.ask(&request).map(|_| ())
    }

    /// What the program logged, cut to what a model should have to read. Empty
    /// for a program that was stopped in the middle of something.
    pub fn logs(&mut self) -> Vec<String> {
        let logs = self.ask(&json!(["logs"])).unwrap_or_default();
        let mut left = MAX_LOG_BYTES;
        let mut kept = Vec::new();
        let lines: Vec<&str> = logs
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        for (index, line) in lines.iter().enumerate() {
            if line.len() > left {
                kept.push(format!("[{} more log lines left out]", lines.len() - index));
                break;
            }
            left -= line.len();
            kept.push((*line).to_string());
        }
        kept
    }
}

/// Why WebAssembly stopped: a limit of the program, or a fault of the engine.
fn stopped(error: wasmtime::Error) -> Failure {
    match error.downcast_ref::<Trap>() {
        Some(Trap::OutOfFuel) => failure(
            FailureKind::Limit,
            "The program computed for too long and was stopped. Tool calls do not count, so look for a loop that does not end.",
        ),
        Some(Trap::StackOverflow) => {
            failure(FailureKind::Limit, "The program nested too many calls.")
        }
        _ if error.to_string() == OUT_OF_MEMORY => {
            failure(FailureKind::Limit, "The program used too much memory.")
        }
        _ => engine_failure(error),
    }
}

/// A thrown value as one line.
fn in_words(thrown: &Value) -> String {
    let part = |name: &str| thrown.get(name).and_then(Value::as_str);
    match (part("tool"), part("name"), part("message")) {
        (Some(tool), _, Some(message)) => format!("{tool} failed: {message}"),
        (None, Some(name), Some(message)) => match thrown.get("line").and_then(Value::as_u64) {
            Some(line) => format!("{name} in line {line}: {message}"),
            None => format!("{name}: {message}"),
        },
        _ => thrown
            .as_str()
            .map_or_else(|| thrown.to_string(), str::to_string),
    }
}

#[cfg(test)]
mod tests;
