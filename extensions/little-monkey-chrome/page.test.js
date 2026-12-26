// @vitest-environment jsdom
import { beforeEach, expect, it, vi } from "vitest";

import { clickElement, pageForQuestion, readPage, typeText } from "./page.js";

// jsdom lays nothing out.
Element.prototype.getBoundingClientRect = () => ({ width: 10, height: 10 });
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
