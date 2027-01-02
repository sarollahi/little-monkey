import { test } from '@playwright/test';

test.describe.configure({ mode: 'serial' });

test('opens', async () => {});

test('fails in the middle', async () => {
  throw new Error('stuck'); // FAILS HERE
});

test('is unreached after that', async () => {});
