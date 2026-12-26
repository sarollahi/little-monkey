import { invoke } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import { writeFile, writeTextFile } from "@tauri-apps/plugin-fs";

import type { ArtifactBlock } from "./artifacts";

export interface FileFormat {
  extension: string;
  /** What people call it; the same in every language. */
  name: string;
  /** Made by the app's document writer instead of saved as it is. */
  made?: boolean;
}

const EXTENSIONS: Record<string, string> = {
  bash: "sh", "c++": "cpp", clojure: "clj", csharp: "cs", "c#": "cs", dockerfile: "dockerfile", elixir: "ex", erlang: "erl", fsharp: "fs",
  golang: "go", haskell: "hs", javascript: "js", julia: "jl", kotlin: "kt", makefile: "mk", markup: "html", "objective-c": "m", perl: "pl",
  powershell: "ps1", python: "py", react: "jsx", ruby: "rb", rust: "rs", shell: "sh", terraform: "tf", typescript: "ts", yaml: "yml", zsh: "sh",
};

/** The files an artifact can be saved as, the usual one first. */
export function fileFormats({ kind, lang }: Pick<ArtifactBlock, "kind" | "lang">): FileFormat[] {
  switch (kind) {
    case "html": return [{ extension: "html", name: "HTML" }];
    case "svg": return [{ extension: "svg", name: "SVG" }];
    case "mermaid": return [{ extension: "mmd", name: "Mermaid" }];
    case "markdown": return [
      { extension: "md", name: "Markdown" },
      { extension: "docx", name: "Word", made: true },
      { extension: "pdf", name: "PDF", made: true },
    ];
    case "table": return [
      { extension: lang === "tsv" ? "tsv" : "csv", name: lang === "tsv" ? "TSV" : "CSV" },
      // The writer reads commas.
      ...(lang === "tsv" ? [] : [{ extension: "xlsx", name: "Excel", made: true }]),
    ];
    default: {
      const extension = EXTENSIONS[lang] ?? (/^[a-z][a-z0-9]{0,7}$/.test(lang) ? lang : "txt");
      return [{ extension, name: extension.toUpperCase() }];
    }
  }
}

/** A title as a file name that every system accepts. */
export function fileName(title: string): string {
  // eslint-disable-next-line no-control-regex
  const name = title.replace(/[<>:"/\\|?*\u0000-\u001f]+/g, " ").trim().replace(/\s+/g, "-").replace(/^[.-]+|[.-]+$/g, "").slice(0, 100);
  return name || "artifact";
}

/** Asks where to, then writes the file. Says whether there is one. */
export async function saveArtifact(block: Pick<ArtifactBlock, "title" | "content">, format: FileFormat): Promise<boolean> {
  const path = await save({
    defaultPath: `${fileName(block.title)}.${format.extension}`,
    filters: [{ name: format.name, extensions: [format.extension] }],
  });
  if (!path) return false;
  if (format.made) {
    const bytes = await invoke<ArrayBuffer>("document_from_text", { format: format.extension, text: block.content });
    await writeFile(path, new Uint8Array(bytes));
  } else {
    await writeTextFile(path, block.content);
  }
  return true;
}
