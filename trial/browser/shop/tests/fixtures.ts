import { test as base } from '@playwright/test';

export const test = base.extend<{ total: number }>({
  total: async ({}, use) => use(5),
});
