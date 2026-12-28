// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";

import { clickElement, coveredParts, pageForQuestion, putFiles, readPage, targetAt, typeText } from "./page.js";

// jsdom lays nothing out.
Element.prototype.getBoundingClientRect = () => ({ left: 0, top: 0, right: 10, bottom: 10, width: 10, height: 10 });
Element.prototype.scrollIntoView = () => undefined;
Object.defineProperty(HTMLElement.prototype, "innerText", {
  configurable: true,
  get() { return this.textContent; },
});

const show = (html) => { document.body.innerHTML = html; };
beforeEach(() => show(""));

it("numbers what can be used and leaves out what is hidden", () => {
  show(`<h1>Cart</h1><a href="/a">Back</a><button disabled>Pay</button>
    <button style="display:none">Hidden</button><input type="checkbox" checked aria-label="Gift">
    <label>Name <input value="Ada"></label>`);
  const page = readPage();
  expect(page.text).toContain("Cart");
  expect(page.elements).toEqual([
    { element: 1, kind: "link", name: "Back" },
    { element: 2, kind: "button", name: "Pay", disabled: true },
    { element: 3, kind: "checkbox", name: "Gift", checked: true },
    { element: 4, kind: "text", name: "Name", value: "Ada" },
  ]);
});

it("never shows or fills in a password, a code or a card", () => {
  show(`<input type="password" aria-label="Password" value="secret">
    <input autocomplete="billing cc-number" aria-label="Card" value="4242">
    <input autocomplete="one-time-code" aria-label="Code" value="123456">`);
  const read = JSON.stringify(readPage());
  for (const secret of ["secret", "4242", "123456"]) expect(read).not.toContain(secret);
  for (const element of [1, 2, 3]) expect(typeText(element, "x", false)).toMatch(/Ask the user/);
  expect(document.querySelector("input").value).toBe("secret");
});

it("goes on in a long text where it left off", () => {
  show(`<p>${"a".repeat(12000)}THE END</p>`);
  expect(readPage().text_goes_on_at).toBe(12000);
  expect(readPage(12000)).toMatchObject({ text: "THE END" });
  expect(readPage(12000).text_goes_on_at).toBeUndefined();
});

it("clicks and types so that the page notices, and says what is wrong", () => {
  show(`<form><input aria-label="Search"><select aria-label="Size"><option value="s">Small</option><option>Large</option></select></form>
    <button>Go</button>`);
  const heard = vi.fn();
  document.querySelector("button").addEventListener("click", () => heard("click"));
  document.querySelector("input").addEventListener("input", (event) => heard(event.target.value));
  document.querySelector("form").requestSubmit = () => heard("submit");
  readPage();
  expect(typeText(1, "shoes", true)).toBe("");
  expect(typeText(2, "Large", false)).toBe("");
  expect(clickElement(3)).toBe("");
  expect(heard.mock.calls.flat()).toEqual(["shoes", "submit", "click"]);
  expect(document.querySelector("select").value).toBe("Large");
  expect(typeText(2, "Huge", false)).toContain("Small, Large");
  expect(typeText(3, "x", false)).toMatch(/does not take text/);
  expect(clickElement(9)).toMatch(/Read the page again/);
});

it("asks about the marked text, or else the whole page", () => {
  show("<p>One</p><p>Two</p>");
  expect(pageForQuestion()).toMatchObject({ selection: "", text: "OneTwo" });
  getSelection().selectAllChildren(document.querySelector("p"));
  expect(pageForQuestion()).toMatchObject({ selection: "One", text: "" });
});

it("says what is at a place, and lets nothing happen in a frame of another site", () => {
  show(`<button aria-label="Buy now"><b>x</b></button><iframe></iframe><input type="password"><canvas></canvas>`);
  readPage();
  const [button, frame, password, canvas] = ["button", "iframe", "input", "canvas"].map((tag) => document.querySelector(tag));
  let there = button.firstChild;
  document.elementFromPoint = () => there;
  expect(targetAt(null, { x: 5, y: 6 })).toMatchObject({ kind: "button", name: "Buy now", x: 5, y: 6 });
  expect(targetAt(1, null)).toMatchObject({ kind: "button", name: "Buy now", x: 5, y: 5 });
  there = canvas;
  expect(targetAt(null, { x: 5, y: 6 })).toMatchObject({ kind: "canvas", name: "" });
  expect(targetAt(1, null).wrong).toMatch(/covered/);
  expect(targetAt(9, null).wrong).toMatch(/Read the page again/);
  expect(targetAt(null, { x: 5, y: 60000 }).wrong).toMatch(/outside/);
  there = frame;
  Object.defineProperty(frame, "contentDocument", { value: null });
  expect(targetAt(null, { x: 5, y: 6 }).wrong).toMatch(/another site/);
  // The keyboard goes where the cursor is.
  expect(targetAt(null, null)).toEqual({ kind: "page", name: "" });
  password.focus();
  expect(targetAt(null, null)).toMatchObject({ kind: "password", secret: true });
});

it("names what a picture must not show", () => {
  Element.prototype.getBoundingClientRect = () => ({ left: 3, top: 4, width: 10, height: 10 });
  show(`<input value="Ada"><input type="password"><input autocomplete="cc-number"><iframe></iframe><iframe></iframe><div></div>`);
  document.querySelector("div").attachShadow({ mode: "open" }).innerHTML = `<input autocomplete="one-time-code">`;
  Object.defineProperty(document.querySelector("iframe"), "contentDocument", { value: null });
  expect(coveredParts().parts).toEqual(Array(4).fill({ x: 3, y: 4, width: 10, height: 10 }));
});

it("puts files into a field, or drops them where the page takes them", () => {
  // jsdom has neither, and its field takes no other list.
  vi.stubGlobal("DataTransfer", class {
    files = [];
    items = { add: (file) => this.files.push(file) };
  });
  vi.stubGlobal("DragEvent", class extends Event {
    constructor(type, init) {
      super(type, init);
      this.dataTransfer = init.dataTransfer;
    }
  });
  show(`<label>Receipt <input type="file" accept=".pdf" style="display:none"></label><button>Zone</button><button>Plain</button>`);
  const [field, zone] = [document.querySelector("input"), document.querySelector("button")];
  let taken = [];
  Object.defineProperty(field, "files", { set: (files) => { taken = files; } });
  const heard = vi.fn();
  field.addEventListener("change", () => heard("change"));
  zone.addEventListener("dragover", (event) => event.preventDefault());
  zone.addEventListener("drop", (event) => heard(event.dataTransfer.files[0].name));

  expect(readPage().elements[0]).toEqual({ element: 1, kind: "file", name: "Receipt", takes: ".pdf" });
  const file = { name: "a.pdf", type: "application/pdf", data: btoa("pdf") };
  expect(putFiles(1, [file])).toBe("");
  expect(taken[0]).toMatchObject({ name: "a.pdf", type: "application/pdf", size: 3 });
  expect(putFiles(1, [file, file])).toMatch(/only one/);
  expect(putFiles(2, [file])).toBe("");
  expect(putFiles(3, [file])).toMatch(/takes no files/);
  expect(heard.mock.calls.flat()).toEqual(["change", "a.pdf"]);
  vi.unstubAllGlobals();
});
