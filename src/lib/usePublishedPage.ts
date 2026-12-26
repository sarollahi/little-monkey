import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

import { errorMessage } from "./errors";

interface Published {
  url: string | null;
  error: string | null;
}
const NOTHING: Published = { url: null, error: null };

/**
 * The address where `page` may run its scripts, for an `<iframe>` with
 * `sandbox="allow-scripts"` and nothing else. The backend serves it with a policy
 * of its own; in a `srcdoc` or `blob:` frame the app's policy would stop every
 * script (see `src-tauri/src/artifacts.rs`). It is forgotten when the caller goes
 * away or has another page.
 */
export function usePublishedPage(page: string | null, kind: "html" | "mcp-app" = "html"): Published {
  const [published, setPublished] = useState(NOTHING);
  useEffect(() => {
    if (page === null) return;
    let gone = false;
    let id: string | null = null;
    const forget = (what: string) => void invoke("artifact_remove", { id: what }).catch(() => {});
    invoke<{ id: string; url: string }>("artifact_publish", { content: page, kind }).then(
      (found) => {
        if (gone) return forget(found.id);
        id = found.id;
        setPublished({ url: found.url, error: null });
      },
      (error: unknown) => {
        if (!gone) setPublished({ url: null, error: errorMessage(error) });
      },
    );
    return () => {
      gone = true;
      if (id !== null) forget(id);
      setPublished(NOTHING);
    };
  }, [page, kind]);
  return published;
}
