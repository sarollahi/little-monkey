import { expect, test } from '@playwright/test';

test('shows its name', async ({ page }) => {
  await page.setContent('<h1>Shop</h1>');
  await expect(page.locator('h1')).toHaveText('Shop');
});
