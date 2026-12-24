import { strict as assert } from "node:assert";
import { test } from "node:test";
import { heat } from "../src/heat.ts";

test("heat is 0 with nothing to compare", () => {
  assert.equal(heat(0, 10), 0);
  assert.equal(heat(5, 0), 0);
  assert.equal(heat(-1, 10), 0);
  assert.equal(heat(5, -10), 0);
});

test("heat grows with the square root of the share, up to 1", () => {
  assert.equal(heat(25, 100), 0.5);
  assert.equal(heat(10, 10), 1);
  assert.equal(heat(20, 10), 1);
});
