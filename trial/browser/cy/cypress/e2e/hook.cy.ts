describe('a table', () => {
  beforeEach(() => {
    throw new Error('no table'); // FAILS HERE
  });

  it('fails in its hook', () => {});

  it('is unreached after that', () => {});
});
