// @vitest-environment jsdom
import { Component, Suspense, type ReactNode } from "react";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { lazy } from "./lazy";

const Hello = ({ name }: { name: string }) => <p>Hello {name}</p>;

class Boundary extends Component<{ children: ReactNode }, { message: string }> {
  state = { message: "" };
  static getDerivedStateFromError(error: Error) {
    return { message: error.message };
  }
  render() {
    return this.state.message || this.props.children;
  }
}

/** Something that finishes loading when it is told to. */
function slow() {
  let finish = () => {};
  const load = vi.fn(
    () => new Promise<{ default: typeof Hello }>((resolve) => { finish = () => resolve({ default: Hello }); }),
  );
  return { load, finish: () => act(async () => finish()) };
}

const show = (element: ReactNode) =>
  render(<Boundary><Suspense fallback="Loading">{element}</Suspense></Boundary>).container;
const wait = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

describe("lazy", () => {
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it("shows the component as soon as it is there, without a fallback before it", async () => {
    const { load, finish } = slow();
    const Greeting = lazy(load);
    expect(load).not.toHaveBeenCalled();

    const page = show(<Greeting name="Ada" />);
    await wait(50);
    expect(page.textContent).toBe("");
    await finish();
    expect(page.textContent).toBe("Hello Ada");
    await wait(1000);
    expect(page.textContent).toBe("Hello Ada");
  });

  it("loads once and is there at once the next time", async () => {
    const { load, finish } = slow();
    const Greeting = lazy(load);
    show(<><Greeting name="Ada" /><Greeting name="Grace" /></>);
    await finish();
    expect(screen.getByText("Hello Grace")).toBeTruthy();
    cleanup();
    expect(show(<Greeting name="Alan" />).textContent).toBe("Hello Alan");
    expect(load).toHaveBeenCalledOnce();
  });

  it("shows the fallback when loading takes long", async () => {
    const { load, finish } = slow();
    const Greeting = lazy(load);
    const page = show(<Greeting name="Ada" />);
    await wait(250);
    expect(page.textContent).toBe("Loading");
    await finish();
    await wait(1000);
    expect(page.textContent).toContain("Hello Ada");
    expect(page.textContent).not.toContain("Loading");
  });

  it("hands a failure to the error boundary and tries again the next time", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const load = vi.fn(async () => ({ default: Hello })).mockRejectedValueOnce(new Error("Gone"));
    const Greeting = lazy(load);
    const page = show(<Greeting name="Ada" />);
    await wait(1);
    expect(page.textContent).toBe("Gone");
    cleanup();
    const again = show(<Greeting name="Ada" />);
    await wait(1);
    expect(again.textContent).toBe("Hello Ada");
  });
});
