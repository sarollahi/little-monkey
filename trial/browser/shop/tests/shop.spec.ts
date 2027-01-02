import { test, expect } from '@playwright/test';

test.beforeEach(async ({ page }) => {
  await page.setContent('<title>Shop</title><h1>Shop</h1><button>Pay</button>');
});

test('shows its name', async ({ page }) => {
  await expect(page).toHaveTitle('Shop');
});

test.describe('the cart', () => {
  test('pays "at once" (1/2) [now] $5', async ({ page }) => {
    await page.getByRole('button', { name: 'Pay' }).click();
  });

  test.describe('with a discount', () => {
    test('fails on the wrong total', async ({ page }) => {
      await expect(page.locator('h1')).toHaveText('Cart', { timeout: 500 }); // FAILS HERE
    });
  });

  test('is skipped while it runs', async () => {
    test.skip(true, 'not there');
  });

  test.skip('is skipped at once', async () => {});

  test.fixme('is skipped until it is mended', async () => {});
});

for (const size of ['small', 'big']) {
  test(`fits a ${size} window`, async ({ page }) => {
    await expect(page.locator('h1')).toBeVisible();
  });
}

test('fails twice, softly', async () => {
  expect.soft(1 + 1).toBe(3); // FAILS HERE
  expect.soft('a').toBe('b');
});

test.fail('is known to break', async () => {
  expect(1).toBe(2);
});

test('fails with an error of its own', { tag: '@slow' }, async () => {
  throw new Error('no money'); // FAILS HERE
});
