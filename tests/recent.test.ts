import assert from "node:assert/strict";
import { test } from "node:test";
import { addRecent, withoutRecent } from "../src/recent.ts";

test("the newest comes first", () => {
  assert.deepEqual(addRecent(["C:\\a", "C:\\b"], "C:\\c"), ["C:\\c", "C:\\a", "C:\\b"]);
  assert.deepEqual(addRecent([], "D:\\x"), ["D:\\x"]);
});

test("a folder is there once, however it is written", () => {
  assert.deepEqual(addRecent(["C:\\b", "C:\\Work"], "c:\\work"), ["C:\\work", "C:\\b"]);
  assert.deepEqual(addRecent(["C:\\b", "C:\\a"], "C:\\a\\"), ["C:\\a", "C:\\b"]);
  assert.deepEqual(addRecent(["C:\\a\\", "C:\\b"], "C:\\a"), ["C:\\a", "C:\\b"]);
});

test("a drive's root keeps its backslash", () => {
  assert.deepEqual(addRecent([], "C:\\"), ["C:\\"]);
  assert.deepEqual(addRecent(["C:\\"], "c:"), ["C:\\"]);
});

test("six are kept, or as many as asked", () => {
  const list = [1, 2, 3, 4, 5, 6].map((n) => `C:\\${n}`);
  assert.deepEqual(addRecent(list, "C:\\new"), ["C:\\new", ...list.slice(0, 5)]);
  assert.deepEqual(addRecent(list, "C:\\6"), ["C:\\6", ...list.slice(0, 5)]);
  assert.deepEqual(addRecent(list, "C:\\new", 2), ["C:\\new", "C:\\1"]);
});

test("no path changes nothing, and the list given stays as it is", () => {
  const list = ["C:\\a"];
  assert.deepEqual(addRecent(list, ""), ["C:\\a"]);
  addRecent(list, "C:\\b");
  assert.deepEqual(list, ["C:\\a"]);
});

test("a folder that is gone leaves the list", () => {
  assert.deepEqual(withoutRecent(["C:\\A", "C:\\b"], "c:\\a\\"), ["C:\\b"]);
});
