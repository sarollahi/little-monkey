import { expect, it, vi } from "vitest";

vi.stubGlobal("chrome", {});
const { parseKey } = await import("./control.js");

it("knows keys by the names that people and models use", () => {
  expect(parseKey("esc", false)).toMatchObject({ key: "Escape", windowsVirtualKeyCode: 27, modifiers: 0, text: "" });
  expect(parseKey("Enter", false)).toMatchObject({ key: "Enter", text: "\r" });
  expect(parseKey("Shift+Tab", false)).toMatchObject({ key: "Tab", modifiers: 8, text: "" });
  expect(parseKey("shift + a", false)).toMatchObject({ key: "A", code: "KeyA", text: "A" });
  expect(parseKey("7", false)).toMatchObject({ code: "Digit7", text: "7" });
  expect(parseKey("+", false)).toMatchObject({ key: "+", text: "+" });
  expect(parseKey("Ctrl++", false)).toMatchObject({ key: "+", modifiers: 2, text: "" });
  expect(parseKey("F5", false)).toMatchObject({ key: "F5", windowsVirtualKeyCode: 116 });
  expect(parseKey("Space", false)).toMatchObject({ key: " ", text: " " });
});

it("means Command by Ctrl on a Mac", () => {
  expect(parseKey("Ctrl+A", false)).toMatchObject({ modifiers: 2, text: "", commands: ["selectAll"] });
  expect(parseKey("Ctrl+A", true)).toMatchObject({ modifiers: 4 });
});

it("leaves the clipboard alone, and says when there is no such key", () => {
  for (const key of ["Ctrl+V", "cmd+c", "Ctrl+Shift+V", "Shift+Insert", "Shift+Delete"]) expect(() => parseKey(key, false), key).toThrow(/clipboard/);
  expect(parseKey("Delete", false)).toMatchObject({ key: "Delete" });
  for (const key of ["Hyper+A", "Nonsense", ""]) expect(() => parseKey(key, false), key).toThrow(/There is no key/);
});
