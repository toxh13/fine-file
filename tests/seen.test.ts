import assert from "node:assert/strict";
import { test } from "node:test";
import { whileSeen } from "../src/seen.ts";

/** A page that is shown and hidden by hand, and the runs counted. */
function page() {
  const doc = Object.assign(new EventTarget(), { hidden: false });
  const see = (seen: boolean) => {
    doc.hidden = !seen;
    doc.dispatchEvent(new Event("visibilitychange"));
  };
  return { doc, see };
}

test("runs on time while the page is seen, never while hidden, once when seen again", (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  const { doc, see } = page();
  let runs = 0;
  const stop = whileSeen(() => runs++, 1000, doc);
  assert.equal(runs, 0);
  t.mock.timers.tick(2000);
  assert.equal(runs, 2);
  see(false);
  t.mock.timers.tick(5000);
  assert.equal(runs, 2);
  see(true);
  assert.equal(runs, 3);
  t.mock.timers.tick(1000);
  assert.equal(runs, 4);
  stop();
  see(false);
  see(true);
  t.mock.timers.tick(3000);
  assert.equal(runs, 4);
});
