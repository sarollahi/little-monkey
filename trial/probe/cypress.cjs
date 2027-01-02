const path = require("node:path");
const dir = path.resolve(__dirname, "../browser");
(async () => {
  const cypress = require(path.join(dir, "node_modules/cypress"));
  const result = await cypress.run({ project: path.join(dir, "cy"), testingType: "e2e", quiet: true, spec: path.join(dir, "cy/cypress/e2e/shop.cy.ts") });
  const { runs, ...rest } = result;
  console.log("RESULT", result.status, JSON.stringify(rest.failures), rest.message ?? "", runs?.[0]?.tests?.map((test) => test.state).join(" "));
  process.exit(0);
})();
