import assert from "node:assert/strict";
import { test } from "node:test";

import { chosenPackages, mergeCatalog } from "./runtimeCatalog.mjs";

const entry = (kind, version) => ({ kind, version, downloadUrl: `https://example.test/${version}` });
const published = [entry("mlx_runtime", "mlx-old"), entry("mflux_image_runtime", "image-old")];

test("a run for one package leaves the entry of the other as it is published", () => {
  assert.deepEqual(mergeCatalog([entry("mlx_runtime", "mlx-new")], published), [entry("mlx_runtime", "mlx-new"), published[1]]);
  assert.deepEqual(mergeCatalog([entry("mflux_image_runtime", "image-new")], published), [
    entry("mflux_image_runtime", "image-new"),
    published[0],
  ]);
});

test("a run for both replaces both, also when nothing was published before", () => {
  const built = [entry("mlx_runtime", "mlx-new"), entry("mflux_image_runtime", "image-new")];
  assert.deepEqual(mergeCatalog(built, published), built);
  assert.deepEqual(mergeCatalog(built, null), built);
});

test("no runtime disappears from the catalog", () => {
  assert.throws(() => mergeCatalog([entry("mlx_runtime", "mlx-new")], null), /mflux_image_runtime is neither built/);
  assert.throws(() => mergeCatalog([entry("mlx_runtime", "mlx-new")], [published[0]]), /mflux_image_runtime is neither built/);
  assert.throws(() => mergeCatalog([], published), /at least one package/);
});

test("an entry without a public address is refused", () => {
  for (const downloadUrl of [undefined, "", "file:///tmp/a.tar.gz"]) {
    assert.throws(() => mergeCatalog([{ kind: "mlx_runtime", downloadUrl }], published), /no address/);
  }
});

test("the workflow's choice names the packages", () => {
  assert.deepEqual(chosenPackages("mlx"), ["mlx"]);
  assert.deepEqual(chosenPackages("image"), ["image"]);
  assert.deepEqual(chosenPackages("both"), ["mlx", "image"]);
  assert.throws(() => chosenPackages("toString"), /packages must be/);
});
