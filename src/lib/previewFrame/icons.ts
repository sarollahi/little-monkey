/** Adds the icons to the preview's frame; see `react.tsx`. */
import * as icons from "lucide-react";

const { modules } = (window as unknown as { $preview: { modules: Record<string, unknown> } }).$preview;

// Models remember names the set no longer has, or never had. One wrong name
// would leave the whole component blank.
modules["lucide-react"] = new Proxy({ ...icons } as Record<string, unknown>, {
  get: (all, name) => all[name as string] ?? (typeof name === "string" && /^[A-Z]/.test(name) ? icons.Circle : undefined),
});
