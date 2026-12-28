import { invoke } from "@tauri-apps/api/core";

export type DocumentBlock =
  | { type: "heading"; level: number; text: string }
  | { type: "paragraph"; text: string }
  | { type: "listItem"; level: number; text: string }
  | { type: "table"; rows: string[][] };

export interface PreviewSheet {
  name: string;
  rows: string[][];
  truncated: boolean;
}

export interface PreviewSlide {
  title: string;
  lines: string[];
  notes: string[];
}

/** Mirrors `DocumentPreview` in `src-tauri/src/document_preview.rs`. */
export type OfficePreview =
  | { kind: "text"; blocks: DocumentBlock[]; truncated: boolean }
  | { kind: "sheets"; sheets: PreviewSheet[]; truncated: boolean }
  | { kind: "slides"; slides: PreviewSlide[]; truncated: boolean };

const IMAGE_TYPES: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  webp: "image/webp",
  bmp: "image/bmp",
  ico: "image/x-icon",
  avif: "image/avif",
};
const OFFICE_TYPES = ["docx", "xlsx", "xlsm", "pptx"];

const extension = (path: string) => /\.([^./\\]+)$/.exec(path)?.[1].toLowerCase() ?? "";

/** How to show a file that is not text, or `null` for everything else. */
export function previewKind(path: string): "pdf" | "image" | "office" | null {
  const type = extension(path);
  if (type === "pdf") return "pdf";
  if (type in IMAGE_TYPES) return "image";
  return OFFICE_TYPES.includes(type) ? "office" : null;
}

export const loadOfficePreview = (path: string) => invoke<OfficePreview>("document_preview", { path });

/** The address of a PDF or picture for a frame or an image. The caller revokes it. */
export async function loadViewUrl(path: string): Promise<string> {
  const bytes = await invoke<ArrayBuffer>("file_view_bytes", { path });
  const type = IMAGE_TYPES[extension(path)] ?? "application/pdf";
  return URL.createObjectURL(new Blob([bytes], { type }));
}

/** `0` is column A and `26` is column AA. */
export function columnName(index: number): string {
  const letter = String.fromCharCode(65 + (index % 26));
  return index < 26 ? letter : columnName(Math.floor(index / 26) - 1) + letter;
}
