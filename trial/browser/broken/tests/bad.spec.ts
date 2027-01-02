import { test } from '@playwright/test';
import { nothing } from './missing'; // BROKEN HERE

test('is unreached in a broken file', async () => nothing());
