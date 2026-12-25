import { describe, expect, it } from "vitest";

import { localPage } from "./localPage";

describe("localPage", () => {
  it.each([
    ["a plain line", "Server running at http://localhost:3000", "http://localhost:3000/"],
    ["the end of a sentence", "Open http://127.0.0.1:8000/.", "http://127.0.0.1:8000/"],
    ["brackets", "Serving HTTP on 0.0.0.0 port 8000 (http://0.0.0.0:8000/) ...", "http://localhost:8000/"],
    ["every IPv6 interface", "listening on http://[::]:8080", "http://localhost:8080/"],
    ["the IPv6 loopback", "http://[::1]:4321/docs/", "http://[::1]:4321/docs/"],
    [
      "colors inside the address",
      "  \u001B[32m➜\u001B[39m  Local:   \u001B[36mhttp://localhost:\u001B[1m5173\u001B[22m/\u001B[39m\r\n",
      "http://localhost:5173/",
    ],
    ["a page below the start page", "Docs: http://localhost:8000/docs\n", "http://localhost:8000/docs"],
    [
      "requests logged later",
      "ready on http://localhost:3000\nGET http://localhost:3000/api/users 200\n",
      "http://localhost:3000/",
    ],
    [
      "a second start on another port",
      "http://localhost:3000/\n^C\nPort 3000 is in use\nhttp://localhost:3001/\n",
      "http://localhost:3001/",
    ],
  ])("finds %s", (_name, output, page) => {
    expect(localPage(output)).toBe(page);
  });

  it.each([
    ["nothing", ""],
    ["another computer", "Network: http://192.168.1.20:5173/ https://example.com/"],
    ["a name that only starts like it", "http://localhost.example.com/ http://127.0.0.10:80/"],
    ["an impossible port", "http://localhost:99999/"],
  ])("does not take %s", (_name, output) => {
    expect(localPage(output)).toBeNull();
  });
});
