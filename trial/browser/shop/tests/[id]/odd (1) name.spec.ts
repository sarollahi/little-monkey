import { test } from '../fixtures';

test('has a total of its own', async ({ total }) => {
  if (total !== 5) throw new Error('wrong');
});

test('fails with a total of its own', async ({ total }) => {
  if (total === 5) throw new Error('right'); // FAILS HERE
});
