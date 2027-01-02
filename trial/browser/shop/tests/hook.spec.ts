import { test } from '@playwright/test';

test.beforeEach(async () => {
  throw new Error('no table'); // FAILS HERE
});

test('fails in its hook', async () => {});
