/**
 * Runs inside the preview's own frame, never in the app: the packages a
 * component may import, and what draws the component. `previewFramePlugin.ts`
 * bundles this file into one script.
 */
import * as React from "react";
import * as ReactDOM from "react-dom";
import { createRoot, hydrateRoot } from "react-dom/client";

type Modules = Record<string, Record<string, unknown>>;
type Component = ($modules: Modules, $exports: Record<string, unknown>, react: typeof React) => void;

const modules: Modules = {
  react: { ...React, default: React },
  "react-dom": { ...ReactDOM, createRoot, default: { ...ReactDOM, createRoot } },
  "react-dom/client": { createRoot, hydrateRoot, default: { createRoot, hydrateRoot } },
};

function Failure({ error }: { error: unknown }) {
  return (
    <pre style={{ margin: 0, padding: 16, color: "#b91c1c", font: "12px/1.5 ui-monospace, monospace", whiteSpace: "pre-wrap" }}>
      {error instanceof Error ? error.message : String(error)}
    </pre>
  );
}

class Boundary extends React.Component<{ children: React.ReactNode }, { error: unknown }> {
  state = { error: null };

  static getDerivedStateFromError(error: unknown) {
    return { error: error ?? "Error" };
  }

  render() {
    return this.state.error === null ? this.props.children : <Failure error={this.state.error} />;
  }
}

function run(component: Component): void {
  const exported: Record<string, unknown> = {};
  const root = document.getElementById("root") as HTMLElement;
  try {
    // An import that only named types asks for a package nobody has.
    component(new Proxy(modules, { get: (all, name: string) => all[name] ?? {} }), exported, React);
  } catch (error) {
    createRoot(root).render(<Failure error={error} />);
    return;
  }
  // Without one, the code has drawn itself.
  const App = exported.default as React.ComponentType | undefined;
  if (App) createRoot(root).render(<Boundary><App /></Boundary>);
}

(window as unknown as { $preview: unknown }).$preview = { modules, run };
