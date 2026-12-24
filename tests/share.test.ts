import { strict as assert } from "node:assert";
import { test } from "node:test";
import { share } from "../src/share.ts";

test("share is 0 with nothing to compare", () => {
  assert.equal(share(0, 10), 0);
  assert.equal(share(5, 0), 0);
  assert.equal(share(-1, 10), 0);
  assert.equal(share(5, -10), 0);
});

test("share is the plain part of the total, up to 1", () => {
  assert.equal(share(25, 100), 0.25);
  assert.equal(share(10, 10), 1);
  assert.equal(share(20, 10), 1);
});
