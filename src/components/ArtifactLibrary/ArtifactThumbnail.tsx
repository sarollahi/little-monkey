import { useEffect, useRef, useState } from "react";

import { containsScriptTag, renderMermaidToSvg, wrapArtifactDocument } from "../../lib/artifacts";
import type { LibraryArtifact } from "../../lib/artifactLibrary";

/** Rows of code shown for what cannot be drawn. */
const CODE_LINES = 14;

/** Makes a drawing as large as its picture, whatever size it asks for: at a
 * quarter of it, a small one could not be made out. */
const FIT_DRAWING =
  "<style>body{box-sizing:border-box;padding:32px}body>svg[viewBox]{width:100%!important;height:100%!important;max-width:none!important}</style>";

/** A small picture of an artifact, drawn only while it is near the visible
 * part of the list. Runs none of its scripts: a page that needs them shows
 * its code. */
export function ArtifactThumbnail({ artifact }: { artifact: Pick<LibraryArtifact, "kind" | "content"> }) {
  const { kind, content } = artifact;
  const boxRef = useRef<HTMLDivElement>(null);
  const [near, setNear] = useState(false);
  const [diagram, setDiagram] = useState<string | null>(null);

  useEffect(() => {
    const box = boxRef.current;
    if (!box) return;
    const observer = new IntersectionObserver((entries) => setNear(entries[entries.length - 1].isIntersecting), {
      rootMargin: "300px",
    });
    observer.observe(box);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!near || kind !== "mermaid" || diagram !== null) return;
    let gone = false;
    renderMermaidToSvg(content)
      .then((svg) => {
        if (!gone) setDiagram(svg);
      })
      .catch(() => {});
    return () => {
      gone = true;
    };
  }, [near, kind, content, diagram]);

  const drawing = kind === "mermaid" ? diagram : kind === "svg" ? content : null;
  const page = drawing
    ? wrapArtifactDocument("svg", FIT_DRAWING + drawing)
    : kind === "html" && !containsScriptTag(content)
      ? content
      : null;

  return (
    <div ref={boxRef} aria-hidden className="relative h-36 overflow-hidden border-b border-border bg-surface-2">
      {near &&
        (page ? (
          <iframe
            title=""
            tabIndex={-1}
            sandbox=""
            srcDoc={page}
            className="pointer-events-none absolute left-0 top-0 h-[400%] w-[400%] origin-top-left scale-25 border-0 bg-white"
          />
        ) : (
          <pre className="m-0 h-full overflow-hidden p-2.5 font-mono text-[10px] leading-snug text-faint">
            {content.split("\n", CODE_LINES).join("\n")}
          </pre>
        ))}
    </div>
  );
}
