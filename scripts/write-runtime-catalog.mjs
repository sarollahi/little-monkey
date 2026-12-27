#!/usr/bin/env node
/**
 * Writes the catalog for the packages that one run of `mlx-package.yml` built.
 *
 *   PACKAGES=mlx CHANNEL=stable MLX_DOWNLOAD_URL=https://… \
 *     node scripts/write-runtime-catalog.mjs <published catalog> <output>
 *
 * The published catalog may be missing only when every package was built.
 */
import { existsSync, readFileSync, writeFileSync } from "node:fs";

import { chosenPackages, mergeCatalog, RUNTIME_PACKAGES } from "./lib/runtimeCatalog.mjs";

const [publishedPath, outputPath] = process.argv.slice(2);
if (!publishedPath || !outputPath) throw new Error("usage: write-runtime-catalog.mjs <published catalog> <output>");
const channel = process.env.CHANNEL;
if (channel !== "stable" && channel !== "beta") throw new Error(`CHANNEL must be stable or beta, got ${JSON.stringify(channel)}`);

const read = (path) => JSON.parse(readFileSync(path, "utf8"));
const built = chosenPackages(process.env.PACKAGES).flatMap((name) => {
  const { catalog, url } = RUNTIME_PACKAGES[name];
  return read(catalog).map((entry) => ({ ...entry, downloadUrl: process.env[url], channel, publishedAtMs: Date.now() }));
});
const catalog = mergeCatalog(built, existsSync(publishedPath) ? read(publishedPath) : null);
writeFileSync(outputPath, `${JSON.stringify(catalog, null, 2)}\n`);
