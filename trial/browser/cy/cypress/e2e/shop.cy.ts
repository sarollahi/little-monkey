describe('the shop', () => {
  beforeEach(() => {
    cy.visit('pages/shop.html');
  });

  it('shows its name', () => {
    cy.title().should('eq', 'Shop');
  });

  context('with a discount', () => {
    it('fails on the wrong "total"', () => {
      cy.get('h1', { timeout: 500 }).should('have.text', 'Cart'); // FAILS HERE
    });
  });

  it.skip('is skipped', () => {});

  for (const size of ['small', 'big']) {
    it(`fits a ${size} window`, () => {
      expect(size).to.be.a('string');
    });
  }

  it('fails with an error of its own', () => {
    throw new Error('no money'); // FAILS HERE
  });

  it('fails when two are not the same', () => {
    expect(1 + 1).to.equal(3); // FAILS HERE
  });
});
