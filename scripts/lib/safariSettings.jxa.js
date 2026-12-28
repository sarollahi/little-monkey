// osascript -l JavaScript scripts/lib/safariSettings.jxa.js open | look <id> | press <id> | question
//
// Reads and clicks the Extensions page of Safari's settings, as a person would. It
// prints JSON. A question for a password is reported and never answered.
const events = Application("System Events");
const safe = (get, other) => { try { return get() ?? other; } catch { return other; } };
const identifier = (one) => String(safe(() => one.attributes.byName("AXIdentifier").value(), ""));
const role = (one) => safe(() => one.role(), "");
function* walk(one, most = 14) {
  yield one;
  if (most > 0) for (const child of safe(() => one.uiElements(), [])) yield* walk(child, most - 1);
}
const windows = () => safe(() => events.processes.byName("Safari").windows(), []);
const settings = () => windows().find((one) => safe(() => one.toolbars[0].buttons.byName("Extensions").exists(), false));
function until(what, get) {
  for (let tries = 0; tries < 40; tries += 1) {
    const found = safe(get, null);
    if (found) return found;
    delay(0.5);
  }
  const said = messages();
  throw new Error(`${what} did not appear${said && `, because Safari says: ${said}`}`);
}
const texts = (one) => [...walk(one, 6)].filter((part) => role(part) === "AXStaticText").map((part) => safe(() => part.value(), "")).join(" ");
/** A message holds up everything else in Safari. It is a window with a text and no tool bar. */
const messages = () => windows().filter((one) => safe(() => one.toolbars().length, 0) === 0).map(texts).filter(Boolean).join(" ");

function open() {
  if (!settings()) {
    const menu = until("Safari's menu", () => events.processes.byName("Safari").menuBars[0].menuBarItems.byName("Safari").menus[0]);
    until("Settings in Safari's menu", () => menu.menuItems().find((one) => /^Settings/.test(safe(() => one.name(), "")))).click();
  }
  until("Safari's settings", settings).toolbars[0].buttons.byName("Extensions").click();
  until("the page Extensions", () => settings().name() === "Extensions");
  return {};
}

/** The box of an extension. Its identifier is the extension's and, in brackets, the team's or UNSIGNED. */
function box(id) {
  const window = settings();
  if (!window) return null;
  for (const one of walk(window)) if (role(one) === "AXCheckBox" && identifier(one).startsWith(`${id} (`)) return one;
  return null;
}

function look(id) {
  const one = box(id);
  return one && { label: identifier(one).slice(id.length + 1).replace(/-checkbox$/, ""), on: Number(one.value()) === 1 };
}

function press(id) {
  until("its box", () => box(id)).actions.byName("AXPress").perform();
  return {};
}

/** What Safari asks after that, in a sheet or in a window of its own. */
function question() {
  const asking = windows().flatMap((one) => [...safe(() => one.sheets(), []), ...(safe(() => one.description(), "") === "alert" ? [one] : [])]);
  for (const one of asking) {
    const parts = [...walk(one, 6)], text = texts(one);
    // The text alone does not tell: Safari warns that an extension can read passwords.
    if (parts.some((part) => ["AXTextField", "AXSecureTextField"].includes(role(part)))) return { password: true, text };
    const yes = parts.find((part) => role(part) === "AXButton" && /^(turn on|enable|ok)/i.test(safe(() => part.name(), "")));
    if (yes) yes.actions.byName("AXPress").perform();
    return { password: false, text };
  }
  return null;
}

function run([what, id]) {
  return JSON.stringify({ open, look, press, question }[what](id));
}
