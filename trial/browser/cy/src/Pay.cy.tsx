import { mount } from 'cypress/react';
import { Pay } from './Pay';

describe('<Pay />', () => {
  it('shows the price', () => {
    mount(<Pay price={5} />);
    cy.get('button').should('have.text', 'Pay 5');
  });

  it('fails on another price', () => {
    mount(<Pay price={5} />);
    cy.get('button', { timeout: 500 }).should('have.text', 'Pay 6'); // FAILS HERE
  });
});
