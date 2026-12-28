// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { installModalFocus } from "./modalFocus";

let stop: () => void = () => {};

/** jsdom has no layout: shown is what is neither hidden nor in a closed section. */
beforeEach(() => {
  Element.prototype.checkVisibility = function (this: Element) {
    const closed = this.closest("details:not([open])");
    return !this.closest("[hidden]") && (!closed || this.tagName === "SUMMARY");
  };
  document.body.innerHTML = '<button id="opener">Open</button><button id="behind">Behind</button>';
  stop = installModalFocus();
});

afterEach(() => {
  stop();
  Reflect.deleteProperty(Element.prototype, "checkVisibility");
  document.body.innerHTML = "";
});

const byId = (id: string) => document.getElementById(id)!;
const nextFrames = () => new Promise((resolve) => setTimeout(resolve, 50));

function open(html: string, id = "window"): HTMLElement {
  const modal = document.createElement("div");
  modal.id = id;
  modal.setAttribute("aria-modal", "true");
  modal.innerHTML = html;
  document.body.append(modal);
  return modal;
}

/** Presses Tab and says whether the browser would still move the focus itself. */
function tab(shiftKey = false): boolean {
  const event = new KeyboardEvent("keydown", { key: "Tab", shiftKey, bubbles: true, cancelable: true });
  return (document.activeElement ?? document.body).dispatchEvent(event);
}

describe("a modal window", () => {
  it("takes the keyboard itself and not its first button", async () => {
    byId("opener").focus();
    const modal = open('<button id="allow">Allow</button>');
    await nextFrames();
    expect(document.activeElement).toBe(modal);
  });

  it("leaves the focus on a field that the window chose", async () => {
    open('<button>Close</button><input id="search" />');
    byId("search").focus();
    await nextFrames();
    expect(document.activeElement).toBe(byId("search"));
  });

  it("goes around inside, in both directions", async () => {
    open('<button id="first">1</button><button>2</button><button id="last">3</button>');
    await nextFrames();
    expect(tab()).toBe(false);
    expect(document.activeElement).toBe(byId("first"));
    expect(tab(true)).toBe(false);
    expect(document.activeElement).toBe(byId("last"));
    expect(tab()).toBe(false);
    expect(document.activeElement).toBe(byId("first"));
    // In between, the browser moves on its own.
    expect(tab()).toBe(true);
  });

  it("brings the keyboard back when it is behind the window", async () => {
    open('<button id="first">1</button>');
    await nextFrames();
    byId("behind").focus();
    expect(tab()).toBe(false);
    expect(document.activeElement).toBe(byId("first"));
  });

  it("skips what is disabled, hidden or out of the order", async () => {
    open('<button disabled>1</button><button hidden>2</button><a href="#" tabindex="-1">3</a><button id="only">4</button>');
    await nextFrames();
    tab();
    expect(document.activeElement).toBe(byId("only"));
  });

  it("does not count the fields of a closed section as the last stop", async () => {
    open('<button id="first">1</button><details><summary id="more">More</summary><input /></details>');
    byId("more").tabIndex = 0;
    byId("more").focus();
    await nextFrames();
    expect(tab()).toBe(false);
    expect(document.activeElement).toBe(byId("first"));
  });

  it("brings the keyboard back when the browser moved it out by itself", async () => {
    open('<button id="first">1</button><button id="middle">2</button><button id="last">3</button>');
    byId("middle").focus();
    await nextFrames();
    expect(tab()).toBe(true);
    byId("behind").focus();
    expect(document.activeElement).toBe(byId("first"));
    byId("middle").focus();
    expect(tab(true)).toBe(true);
    byId("behind").focus();
    expect(document.activeElement).toBe(byId("last"));
  });

  it("leaves a key alone that the window has handled", async () => {
    const modal = open('<textarea id="terminal"></textarea>');
    modal.addEventListener("keydown", (event) => event.preventDefault());
    byId("terminal").focus();
    await nextFrames();
    tab();
    expect(document.activeElement).toBe(byId("terminal"));
  });

  it("returns the keyboard to where it was, also through two windows", async () => {
    byId("opener").focus();
    const outer = open('<button id="ask">Ask</button>', "outer");
    await nextFrames();
    byId("ask").focus();
    const inner = open("<button>Allow</button>", "inner");
    await nextFrames();
    expect(document.activeElement).toBe(inner);
    inner.remove();
    await nextFrames();
    expect(document.activeElement).toBe(byId("ask"));
    outer.remove();
    await nextFrames();
    expect(document.activeElement).toBe(byId("opener"));
  });

  it("does nothing while no window is open", () => {
    byId("behind").focus();
    expect(tab()).toBe(true);
    expect(document.activeElement).toBe(byId("behind"));
  });
});
