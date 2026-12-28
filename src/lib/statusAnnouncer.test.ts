// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installStatusAnnouncer } from "./statusAnnouncer";

let stop: () => void = () => {};

beforeEach(() => {
  vi.useFakeTimers();
  document.body.innerHTML = '<main id="app"></main>';
  stop = installStatusAnnouncer();
});

afterEach(() => {
  stop();
  vi.useRealTimers();
});

const spoken = () => document.querySelector("body > .sr-only")!.textContent;

/** Adds what a component would draw, and lets the announcer do its work. */
async function draw(html: string, passed = 60): Promise<void> {
  const holder = document.createElement("template");
  holder.innerHTML = html;
  document.getElementById("app")!.append(holder.content);
  await Promise.resolve();
  vi.advanceTimersByTime(passed);
}

describe("the status announcer", () => {
  it("is there and empty before any message", () => {
    expect(spoken()).toBe("");
  });

  it("repeats a message that arrives together with its region", async () => {
    await draw('<p role="status">Saved.</p>');
    expect(spoken()).toBe("Saved.");
  });

  it("says the same message again when it comes a second time", async () => {
    await draw('<p role="status">Saved.</p>');
    await draw('<p role="status">Saved.</p>', 10);
    expect(spoken()).toBe("");
    vi.advanceTimersByTime(60);
    expect(spoken()).toBe("Saved.");
  });

  it("says two messages of the same moment together", async () => {
    await draw('<p role="status">Saved.</p><p aria-live="polite">Synced.</p>');
    expect(spoken()).toBe("Saved. Synced.");
  });

  it("stays silent about alerts, empty regions and what a whole panel contains", async () => {
    await draw('<p role="alert">Failed.</p>');
    await draw('<p role="status"></p>');
    await draw('<section><p role="status">Ready</p></section>');
    await draw('<div aria-hidden="true"></div>');
    expect(spoken()).toBe("");
  });

  it("does not repeat what another region already announces", async () => {
    document.getElementById("app")!.setAttribute("aria-live", "polite");
    await draw('<p role="status">Saved.</p>');
    expect(spoken()).toBe("");
  });

  it("forgets the message, so that nobody finds an old one", async () => {
    await draw('<p role="status">Saved.</p>');
    vi.advanceTimersByTime(5_000);
    expect(spoken()).toBe("");
  });
});
