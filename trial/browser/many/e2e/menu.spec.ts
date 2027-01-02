import { test, expect } from '@playwright/test';

test('opens everywhere', async ({ page }) => {
  await page.setContent('<p>Menu</p>');
  await expect(page.getByText('Menu')).toBeVisible();
});

test('fails on a phone only', async ({ isMobile }) => {
  expect(isMobile).toBe(false); // FAILS HERE
});

test('is skipped on a phone only', async ({ isMobile }) => {
  test.skip(isMobile, 'not on a phone');
});
