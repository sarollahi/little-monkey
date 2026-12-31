// @vitest-environment jsdom
import { afterEach, expect, it, vi } from "vitest";
import { fileName, linkedFile, loadFile, sendFile } from "./save.js";

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.innerHTML = "";
});

it("finds what a link or a picture stands for", () => {
  document.body.innerHTML = '<a href="/r.csv" download="Report.csv"><b data-little-monkey="1">Report</b></a><img data-little-monkey="2" src="/a.png"><button data-little-monkey="3">Export</button>';
  expect(linkedFile(1)).toEqual({ url: "http://localhost:3000/r.csv", name: "Report.csv" });
  expect(linkedFile(2).url).toBe("http://localhost:3000/a.png");
  expect(linkedFile(3).wrong).toContain("no address");
  expect(linkedFile(9).wrong).toContain("no element 9");
  expect(linkedFile(null, "files/x.pdf").url).toBe("http://localhost:3000/files/x.pdf");
});

it("reads the name that the site gives a file", () => {
  const name = (named, url = "https://a.test/get?id=1") => fileName(named, url);
  expect(name('attachment; filename="a \\"b\\".csv"')).toBe('a "b".csv');
  expect(name("attachment; filename=plain.csv; size=3")).toBe("plain.csv");
  expect(name("attachment; filename=\"x\"; filename*=UTF-8''K%C3%B6p.pdf")).toBe("Köp.pdf");
  expect(name("", "https://a.test/files/My%20plan.pdf?x=1")).toBe("My plan.pdf");
  expect(name("", "blob:https://a.test/1234")).toBe("");
});

it("goes to another site only when the user allowed it", async () => {
  vi.stubGlobal("chrome", { tabs: { get: async () => ({ url: "https://a.test/" }) } });
  const link = async () => ({ url: "https://cdn.test/x.zip", name: "" });
  await expect(loadFile(4, { element: 1 }, link, async () => false)).rejects.toThrow("cdn.test, which the user has not allowed");
  vi.stubGlobal("fetch", async (url) => ({ ok: true, url, headers: new Headers({ "content-type": "application/zip" }), arrayBuffer: async () => new Uint8Array([80, 75]).buffer }));
  expect(await loadFile(4, { element: 1 }, link, async () => true)).toMatchObject({ data: "UEs=", size: 2, name: "x.zip" });
});

it("sends a file in parts that can be read alone, and an empty one too", () => {
  const sent = [];
  const note = sendFile((part) => sent.push(part), { data: "A".repeat(1_600_004), name: "x", type: "Text/CSV; charset=utf-8", size: 3 });
  expect(sent.map(({ data }) => data.length)).toEqual([800000, 800000, 4]);
  expect(note).toMatchObject({ name: "x", type: "text/csv", size: 3, file: sent[0].file });
  sendFile((part) => sent.push(part), { data: "", name: "x", type: "", size: 0 });
  expect(sent).toHaveLength(4);
});
