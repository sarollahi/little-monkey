// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
const openUrl = vi.fn();
let refused: ((event: { payload: string }) => void) | null = null;
vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  invoke: (...args: unknown[]) => invoke(...args),
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () => ({
    listen: async (name: string, handler: typeof refused) => {
      expect(name).toBe("navigation-refused");
      refused = handler;
      return () => {
        refused = null;
      };
    },
  }),
}));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: (...args: unknown[]) => openUrl(...args) }));

import { columnName, previewKind, type OfficePreview } from "../../lib/documentPreview";
import { useWorkspaceStore } from "../../store/workspaceStore";
import { DocumentPreview } from "./DocumentPreview";
import { FileTree } from "./FileTree";

const createObjectURL = vi.fn((_: Blob) => "blob:tauri://localhost/1");
const revokeObjectURL = vi.fn();
const answer = (preview: OfficePreview) => invoke.mockResolvedValue(preview);

beforeEach(() => {
  invoke.mockReset();
  openUrl.mockReset().mockResolvedValue(undefined);
  createObjectURL.mockClear();
  revokeObjectURL.mockClear();
  Object.assign(URL, { createObjectURL, revokeObjectURL });
});
afterEach(cleanup);

describe("DocumentPreview", () => {
  it("shows a PDF in a frame, and frees it afterwards", async () => {
    invoke.mockResolvedValue(new ArrayBuffer(8));
    const { unmount } = render(<DocumentPreview path="docs/Report.PDF" />);
    const frame = await screen.findByTitle("docs/Report.PDF");
    expect(frame.getAttribute("src")).toBe("blob:tauri://localhost/1");
    expect(invoke).toHaveBeenCalledWith("file_view_bytes", { path: "docs/Report.PDF" });
    expect(createObjectURL.mock.calls[0][0].type).toBe("application/pdf");
    expect(revokeObjectURL).not.toHaveBeenCalled();
    unmount();
    expect(revokeObjectURL).toHaveBeenCalledWith("blob:tauri://localhost/1");
  });

  it("asks before it opens a link of a PDF, and only opens web links", async () => {
    invoke.mockResolvedValue(new ArrayBuffer(8));
    render(<DocumentPreview path="a.pdf" />);
    await waitFor(() => expect(refused).not.toBeNull());
    act(() => refused?.({ payload: "file:///etc/passwd" }));
    expect(screen.queryByRole("alert")).toBeNull();

    act(() => refused?.({ payload: "https://example.com/a" }));
    expect(screen.getByRole("alert").textContent).toContain("https://example.com/a");
    expect(openUrl).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByRole("alert")).toBeNull();

    act(() => refused?.({ payload: "https://example.com/b" }));
    fireEvent.click(screen.getByRole("button", { name: "Open in browser" }));
    expect(openUrl.mock.calls).toEqual([["https://example.com/b"]]);
  });

  it("does not keep a file that arrives after another one was chosen", async () => {
    let arrive: (bytes: ArrayBuffer) => void = () => {};
    invoke.mockImplementationOnce(() => new Promise((resolve) => (arrive = resolve)));
    const { rerender } = render(<DocumentPreview path="slow.png" />);
    answer({ kind: "text", blocks: [{ type: "paragraph", text: "Second" }], truncated: false });
    rerender(<DocumentPreview path="b.docx" />);
    await screen.findByText("Second");
    await act(async () => arrive(new ArrayBuffer(8)));
    expect(screen.queryByRole("img")).toBeNull();
    expect(revokeObjectURL).toHaveBeenCalledTimes(1);
  });

  it("shows the text of a Word file", async () => {
    answer({
      kind: "text",
      truncated: true,
      blocks: [
        { type: "heading", level: 2, text: "Plan" },
        { type: "listItem", level: 1, text: "Point" },
        { type: "table", rows: [["A", "B"]] },
      ],
    });
    render(<DocumentPreview path="a.docx" />);
    expect(await screen.findByRole("heading", { level: 2, name: "Plan" })).toBeTruthy();
    expect(screen.getAllByRole("cell").map((cell) => cell.textContent)).toEqual(["A", "B"]);
    expect(screen.getByText(/only the first part is shown/)).toBeTruthy();
  });

  it("switches between the sheets of a workbook", async () => {
    answer({
      kind: "sheets",
      truncated: false,
      sheets: [
        { name: "Costs", rows: [["Chair", "10"]], truncated: false },
        { name: "Empty", rows: [], truncated: false },
      ],
    });
    render(<DocumentPreview path="a.xlsx" />);
    const table = await screen.findByRole("table");
    expect(within(table).getAllByRole("columnheader").map((cell) => cell.textContent)).toEqual(["", "A", "B"]);
    expect(within(table).getByRole("rowheader").textContent).toBe("1");
    fireEvent.click(screen.getByRole("tab", { name: "Empty" }));
    expect(screen.queryByRole("table")).toBeNull();
    expect(screen.getByText("There is nothing in here.")).toBeTruthy();
  });

  it("shows slides with their notes, and says why a file cannot be read", async () => {
    answer({ kind: "slides", slides: [{ title: "Hello", lines: ["One"], notes: ["Wave"] }], truncated: false });
    const { rerender } = render(<DocumentPreview path="a.pptx" />);
    const slide = (await screen.findByRole("heading", { name: "Hello" })).closest("li")!;
    expect(slide.textContent).toBe("Slide 1HelloOneSpeaker notesWave");
    invoke.mockRejectedValue("This file has a password");
    rerender(<DocumentPreview path="b.pptx" />);
    expect(await screen.findByText("This file has a password")).toBeTruthy();
  });
});

describe("FileTree", () => {
  it("previews a document in place of its text, and in a large view", async () => {
    useWorkspaceStore.setState({ roots: [{ path: "/w", label: "w", is_primary: true }] } as never);
    invoke.mockImplementation(async (command: string, args: { path: string }) => {
      if (command === "tool_list_dir") return [{ name: "a.docx", is_dir: false, size: 5 }, { name: "b.txt", is_dir: false, size: 5 }];
      if (command === "document_preview") return { kind: "text", blocks: [{ type: "paragraph", text: "From Word" }], truncated: false };
      if (command === "tool_read_file") return `text of ${args.path}`;
      return null;
    });
    const onSelectFile = vi.fn();
    render(<FileTree onSelectFile={onSelectFile} />);
    fireEvent.click(await screen.findByText("a.docx"));
    expect(await screen.findByText("From Word")).toBeTruthy();
    expect(onSelectFile).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Open larger" }));
    expect(await within(screen.getByRole("dialog")).findByText("From Word")).toBeTruthy();
    expect(screen.getAllByText("From Word")).toHaveLength(1);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();

    fireEvent.click(screen.getByText("b.txt"));
    expect(await screen.findByText("text of b.txt")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Open larger" })).toBeNull();
  });
});

describe("helpers", () => {
  it("knows which files it can show", () => {
    expect(["a.pdf", "b/c.JPG", "d.xlsm", "e.svg", "f.doc", "pdf", "x.pdf/readme", ".png.txt"].map(previewKind)).toEqual([
      "pdf", "image", "office", null, null, null, null, null,
    ]);
  });

  it("names columns like a spreadsheet", () => {
    expect([0, 25, 26, 51, 52, 701, 702].map(columnName)).toEqual(["A", "Z", "AA", "AZ", "BA", "ZZ", "AAA"]);
  });
});
