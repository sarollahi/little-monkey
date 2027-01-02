import { defineConfig } from '@playwright/test';

// As the browser of Cypress, and as Chrome itself.
export default defineConfig({
  testDir: './tests',
  use: { launchOptions: { chromiumSandbox: true } },
});
