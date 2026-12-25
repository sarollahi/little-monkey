// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { makePage, readyPage } from "./previewPage";

/** Runs the scripts of a page the way its frame does, and gives what it drew. */
async function shown(page: string): Promise<HTMLElement> {
  const parsed = new DOMParser().parseFromString(page, "text/html");
  document.body.innerHTML = '<div id="root"></div>';
  for (const script of parsed.querySelectorAll("script")) window.eval(script.textContent ?? "");
  const root = document.getElementById("root") as HTMLElement;
  await vi.waitFor(() => expect(root.innerHTML).not.toBe(""));
  return root;
}

afterEach(() => {
  document.body.innerHTML = "";
});

describe("makePage", () => {
  it("draws a component with state, icons, d3 and its styles", async () => {
    const page = await makePage("react", `
      import { useState } from "react";
      import { Sun, NoSuchIconAnywhere } from "lucide-react";
      import * as d3 from "d3";
      import { Props } from "./types";
      export default function Panel(props: Props) {
        const [n, setN] = useState<number>(d3.max([1, 3, 2]) ?? 0);
        return <button className="bg-indigo-600 hover:bg-indigo-700 md:p-8" onClick={() => setN(n + 1)}><Sun /><NoSuchIconAnywhere /> {n} {"</script><b>"}</button>;
      }`);
    expect(page).toContain(".bg-indigo-600 {");
    expect(page).toContain("hover\\:bg-indigo-700");
    const root = await shown(page);
    const button = root.querySelector("button") as HTMLButtonElement;
    expect(button.textContent).toBe(" 3 </script><b>");
    expect(button.querySelectorAll("svg")).toHaveLength(2);
    button.click();
    await vi.waitFor(() => expect(button.textContent).toContain("4"));
  });

  it("leaves out what a component does not import", async () => {
    const small = await makePage("react", "export default () => <p>hi</p>");
    expect(small.length).toBeLessThan(300_000);
  });

  it("shows what went wrong instead of a blank page", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const drawn = await shown(await makePage("react", "export default function A() { return <p>{missing.name}</p>; }"));
    expect(drawn.textContent).toBe("missing is not defined");
    const loaded = await shown(await makePage("react", "const a = missing.name; export default () => <p>{a}</p>;"));
    expect(loaded.textContent).toBe("missing is not defined");
    await expect(makePage("react", "import { Bar } from 'recharts'; export default () => <Bar />;")).rejects.toThrow('import "recharts"');
  });

  it("gives a page the Tailwind styles it would have loaded", async () => {
    const page = `<html><head><script src="https://cdn.tailwindcss.com?plugins=forms"></script><script>tailwind.config = {}</script></head><body class="p-4"></body></html>`;
    expect(readyPage("html", page)).toBeNull();
    const styled = await makePage("html", page);
    expect(styled).not.toContain("cdn.tailwindcss.com");
    expect(styled).toContain("padding: calc(var(--spacing) * 4)");
    expect(styled.indexOf("window.tailwind = {}")).toBeLessThan(styled.indexOf("tailwind.config = {}"));
    expect(readyPage("html", "<p>plain</p>")).toBe("<p>plain</p>");
  });
});
