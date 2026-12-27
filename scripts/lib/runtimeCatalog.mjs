/**
 * The catalog that installed apps read holds one entry per runtime package.
 * A run that builds one package replaces its entry and leaves the others as
 * they are published, because the app adopts the file as a whole: a missing
 * entry would take that runtime away from new installations.
 */

/** The packages the workflow can publish, by the name of its input. */
export const RUNTIME_PACKAGES = {
  mlx: { kind: "mlx_runtime", catalog: "packaging/mlx/mlx-catalog.json", url: "MLX_DOWNLOAD_URL" },
  image: { kind: "mflux_image_runtime", catalog: "packaging/mflux/mflux-catalog.json", url: "MFLUX_DOWNLOAD_URL" },
};

/** The names behind one choice of the workflow: `mlx`, `image` or `both`. */
export function chosenPackages(choice) {
  if (choice === "both") return Object.keys(RUNTIME_PACKAGES);
  if (Object.hasOwn(RUNTIME_PACKAGES, choice)) return [choice];
  throw new Error(`packages must be both, ${Object.keys(RUNTIME_PACKAGES).join(" or ")}, got ${JSON.stringify(choice)}`);
}

/**
 * `built` with the published entries of every other package behind it.
 *
 * `published` is null when no catalog was ever published. Then every package
 * has to be in `built`.
 */
export function mergeCatalog(built, published) {
  const kinds = new Set(built.map((entry) => entry.kind));
  if (built.length === 0 || kinds.size !== built.length) {
    throw new Error("a run publishes at least one package, and each of them once");
  }
  for (const entry of built) {
    if (!/^https:\/\//.test(entry.downloadUrl ?? "")) {
      throw new Error(`${entry.kind} has no address to download it from: ${JSON.stringify(entry.downloadUrl)}`);
    }
  }
  const kept = (published ?? []).filter((entry) => !kinds.has(entry.kind));
  for (const { kind } of Object.values(RUNTIME_PACKAGES)) {
    if (!kinds.has(kind) && !kept.some((entry) => entry.kind === kind)) {
      throw new Error(`${kind} is neither built in this run nor in the published catalog`);
    }
  }
  return [...built, ...kept];
}
