import { use, useEffect, useState, type ComponentProps, type ComponentType } from "react";

/** How long nothing is shown before the `Suspense` around it shows its fallback. */
const PATIENCE_MS = 200;

/**
 * React's `lazy`, for code that is part of the app.
 *
 * With React's own, the `Suspense` fallback is shown at once, and React then
 * waits 300 ms before it replaces a fallback. Code that is already on this
 * computer takes a few milliseconds to load, so nearly all of that was waiting:
 * every panel, dialog and menu was a third of a second late the first time.
 *
 * This shows nothing for a moment instead. The fallback only appears if the
 * code really takes long.
 */
// eslint-disable-next-line @typescript-eslint/no-explicit-any -- as in React's own type
export function lazy<T extends ComponentType<any>>(load: () => Promise<{ default: T }>): ComponentType<ComponentProps<T>> {
  let loaded: T | null = null;
  let loading: Promise<T> | null = null;

  function start(): Promise<T> {
    loading ??= load().then(
      (module) => (loaded = module.default),
      (error: unknown) => {
        // The next time it is shown it tries again.
        loading = null;
        throw error;
      },
    );
    return loading;
  }

  return function Lazy(props: ComponentProps<T>) {
    const [arrived, setArrived] = useState<{ component: T } | null>(() => loaded && { component: loaded });
    const [waiting, setWaiting] = useState<Promise<T> | null>(null);

    useEffect(() => {
      if (arrived) return;
      let mounted = true;
      const code = start();
      // `use` below takes over: it shows the fallback, or hands the error to the boundary.
      const giveUp = () => mounted && setWaiting(code);
      const timer = setTimeout(giveUp, PATIENCE_MS);
      code.then((component) => mounted && setArrived({ component }), giveUp);
      return () => {
        mounted = false;
        clearTimeout(timer);
      };
    }, [arrived]);

    const Component: ComponentType<ComponentProps<T>> | null = arrived?.component ?? (waiting && use(waiting));
    return Component && <Component {...props} />;
  };
}
