// @vitest-environment jsdom
import { afterEach, expect, it } from "vitest";
import { cleanup, render } from "@testing-library/react";

import { Phrase } from "./Phrase";

afterEach(cleanup);

it("puts the elements where the text has them", () => {
  const parts = { command: <code>run</code>, name: <em>it</em> };
  const { container } = render(<Phrase text="{{name}} first, then {{command}}." parts={parts} />);
  expect(container.innerHTML).toBe("<em>it</em> first, then <code>run</code>.");
});
