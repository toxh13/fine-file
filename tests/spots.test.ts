import assert from "node:assert/strict";
import { test } from "node:test";
import { childTowards, cutSpots, keepSpot, sameLayout, spotAt, type Layout, type Spot } from "../src/spots.ts";

const bySize: Layout = { view: "list", sort: { key: "size", desc: true }, columns: 0 };
const spot = (path: string, top = 0): Spot => ({ path, ...bySize, top, focus: null, selected: [] });

test("the child on the way up", () => {
  assert.equal(childTowards("D:\\a\\b\\c", "D:\\a"), "D:\\a\\b");
  assert.equal(childTowards("D:\\a\\b", "D:\\a"), "D:\\a\\b");
  assert.equal(childTowards("D:\\a", "D:\\"), "D:\\a");
  assert.equal(childTowards("D:\\a\\b\\c", "D:\\"), "D:\\a");
  assert.equal(childTowards("\\\\srv\\share\\a", "\\\\srv\\share"), "\\\\srv\\share\\a");
  assert.equal(childTowards("D:\\Work\\Old", "d:\\work"), "D:\\Work\\Old");
  assert.equal(childTowards("D:\\İ\\b\\c", "d:\\İ"), "D:\\İ\\b"); // grows a letter in lower case
});
test("no child: the same folder, or not one above", () => {
  assert.equal(childTowards("D:\\a", "D:\\a"), null);
  assert.equal(childTowards("D:\\a", "d:\\A"), null);
  assert.equal(childTowards("D:\\", "D:\\"), null);
  assert.equal(childTowards("D:\\ab", "D:\\a"), null);
  assert.equal(childTowards("D:\\a", "D:\\a\\b"), null);
  assert.equal(childTowards("D:\\a", "C:\\"), null);
  assert.equal(childTowards("\\\\srv\\share\\a", "\\"), null);
});
test("a spot belongs to its entry and folder", () => {
  const spots = new Map<number, Spot>();
  keepSpot(spots, 1, spot("D:\\Work", 300));
  assert.equal(spotAt(spots, 1, "D:\\Work")?.top, 300);
  assert.equal(spotAt(spots, 1, "d:\\work")?.top, 300);
  assert.equal(spotAt(spots, 1, "D:\\other"), null);
  assert.equal(spotAt(spots, 0, "D:\\Work"), null);
});
test("the same folder twice in the history has two spots", () => {
  const spots = new Map<number, Spot>();
  keepSpot(spots, 0, spot("D:\\a", 100));
  keepSpot(spots, 2, spot("D:\\a", 700));
  assert.equal(spotAt(spots, 0, "D:\\a")?.top, 100);
  assert.equal(spotAt(spots, 2, "D:\\a")?.top, 700);
});
test("left with nothing to keep, the entry has no spot, not an old one", () => {
  const spots = new Map<number, Spot>();
  keepSpot(spots, 0, spot("D:\\a", 100));
  keepSpot(spots, 0, null);
  assert.equal(spotAt(spots, 0, "D:\\a"), null);
});
test("a spot survives going on and back", () => {
  const spots = new Map<number, Spot>();
  keepSpot(spots, 0, spot("D:\\a", 100)); // on to D:\a\b
  cutSpots(spots, 1);
  keepSpot(spots, 1, spot("D:\\a\\b", 200)); // back
  assert.equal(spotAt(spots, 0, "D:\\a")?.top, 100);
  keepSpot(spots, 0, spot("D:\\a", 150)); // forward
  assert.equal(spotAt(spots, 1, "D:\\a\\b")?.top, 200);
  assert.equal(spotAt(spots, 0, "D:\\a")?.top, 150);
});
test("the spot of a cut entry is gone", () => {
  const spots = new Map<number, Spot>();
  for (const i of [0, 1, 2, 3]) keepSpot(spots, i, spot("D:\\a", i));
  cutSpots(spots, 2);
  assert.equal(spotAt(spots, 1, "D:\\a")?.top, 1);
  assert.equal(spotAt(spots, 2, "D:\\a"), null);
  assert.equal(spotAt(spots, 3, "D:\\a"), null);
});
test("a scroll position counts only in the layout it was taken in", () => {
  const kept = spot("D:\\a", 300);
  assert.equal(sameLayout(kept, { ...bySize, sort: { ...bySize.sort } }), true);
  assert.equal(sameLayout(kept, { ...bySize, view: "grid" }), false);
  assert.equal(sameLayout(kept, { ...bySize, sort: { key: "name", desc: true } }), false);
  assert.equal(sameLayout(kept, { ...bySize, sort: { key: "size", desc: false } }), false);
  const icons: Layout = { ...bySize, view: "grid", columns: 8 };
  assert.equal(sameLayout({ ...kept, ...icons }, icons), true);
  assert.equal(sameLayout({ ...kept, ...icons }, { ...icons, columns: 6 }), false);
});
