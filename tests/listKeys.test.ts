import assert from "node:assert/strict";
import { test } from "node:test";
import { isInAny, pathKey } from "../src/format.ts";
import { findTyped, keysOf, nextStaying, pageStep, typedKey } from "../src/listKeys.ts";

test("Home, End and pages", () => {
  assert.equal(pageStep("Home", 5, 100, 10), 0);
  assert.equal(pageStep("End", 5, 100, 10), 99);
  assert.equal(pageStep("PageDown", 5, 100, 10), 15);
  assert.equal(pageStep("PageDown", 95, 100, 10), 99);
  assert.equal(pageStep("PageUp", 5, 100, 10), 0);
  assert.equal(pageStep("PageDown", -1, 100, 10), 10);
  assert.equal(pageStep("End", -1, 0, 10), null);
  assert.equal(pageStep("a", 0, 100, 10), null);
});
test("names as two-set keys", () => {
  assert.equal(keysOf("문서"), "anstj");
  assert.equal(keysOf("문서".normalize("NFD")), "anstj");
  assert.equal(keysOf("까치"), "rkcl");       // shift does not count
  assert.equal(keysOf("과일"), "rhkdlf");
  assert.equal(keysOf("넋 A1"), "sjrt a1");
  assert.equal(keysOf("ㅋㅋ"), "zz");
});
test("a key as typed", () => {
  assert.deepEqual(typedKey({ key: "a", code: "KeyA" }), { key: "a", hangul: false });
  assert.deepEqual(typedKey({ key: "A", code: "KeyA" }), { key: "a", hangul: false });
  assert.deepEqual(typedKey({ key: "ㅁ", code: "KeyA" }), { key: "a", hangul: true });
  assert.deepEqual(typedKey({ key: "Process", code: "KeyA" }), { key: "a", hangul: true });
  assert.deepEqual(typedKey({ key: "Process", code: "Digit1" }), { key: "1", hangul: true });
  assert.deepEqual(typedKey({ key: "_", code: "Minus" }), { key: "_", hangul: false });
  assert.equal(typedKey({ key: "Enter", code: "Enter" }), null);
  assert.equal(typedKey({ key: "Process", code: "Enter" }), null);
});
test("going to what was typed", () => {
  const n = ["1", "10", "11", "Alpha", "apple", "문서", "무지개"];
  assert.equal(findTyped(n, -1, "a"), 3);
  assert.equal(findTyped(n, 3, "a"), 4);      // a new search starts after the focus
  assert.equal(findTyped(n, 4, "a"), 3);      // and goes around
  assert.equal(findTyped(n, 3, "al"), 3);     // more letters: the focused one still counts
  assert.equal(findTyped(n, 3, "ap"), 4);
  assert.equal(findTyped(n, 3, "aa"), 4);     // the same letter again: the next one
  assert.equal(findTyped(n, 0, "11"), 2);     // unless a name begins so
  assert.equal(findTyped(n, -1, "an"), 5);
  assert.equal(findTyped(n, 5, "anw"), 6);
  assert.equal(findTyped(n, 0, "zz"), -1);
  assert.equal(findTyped(n, 5, "1"), 0);
  // The letters as they are first, the same keys in Korean when no name has them; the other way
  // round when the key came as Korean.
  assert.equal(findTyped(n, -1, "a", true), 5);
  assert.equal(findTyped(n, 5, "a", true), 6);
  assert.equal(findTyped(n, 6, "a", true), 5);
  assert.equal(findTyped(n, -1, "al", true), 3);
});
test("names in both, and what an IME hides", () => {
  assert.equal(typedKey({ key: "Process", code: "Space" })?.key, " ");
  assert.equal(typedKey({ key: "Shift", code: "ShiftLeft" }), null);
  assert.equal(findTyped(["alpha", "1문서"], -1, "1an"), 1);
  assert.equal(findTyped(["alpha", "문서 b".normalize("NFD")], -1, "anstj b", true), 1);
  assert.equal(findTyped(["닭ㄳ", "쌓기"], -1, "ekfrrt"), 0);
  assert.equal(findTyped(["닭ㄳ", "쌓기"], -1, "tkgrl"), 1);
  assert.equal(findTyped(["alpha"], -1, ""), -1);
  assert.equal(findTyped([], -1, "a"), -1);
});
test("letters typed across 한/영, and accents", () => {
  assert.equal(findTyped(["rk1.txt", "가1.txt"], -1, "rk1", true), 1);
  assert.equal(findTyped(["rk1.txt", "가1.txt"], -1, "rk1"), 0);
  assert.equal(findTyped(["elan", "étude".normalize("NFD")], -1, "é"), 1);
  assert.equal(findTyped(["étude".normalize("NFD"), "Elan"], -1, "e"), 1);
});
test("in one of many folders", () => {
  const gone = new Set(["c:\\t\\proj", "\\\\nas\\share\\a"]);
  assert.equal(isInAny("c:\\t\\proj", gone), true);
  assert.equal(isInAny("c:\\t\\proj\\sub\\a.txt", gone), true);
  assert.equal(isInAny("c:\\t\\proj2", gone), false);
  assert.equal(isInAny("c:\\t", gone), false);
  assert.equal(isInAny("\\\\nas\\share\\a\\b", gone), true);
  assert.equal(isInAny("\\\\nas\\share", gone), false);
});
test("the next row after a delete", () => {
  /** The rows (under C:\t) and those really deleted, as the list asks it. */
  const next = (names: string[], deleted: string[], there = names) => {
    const path = (n: string) => `C:\\t\\${n}`;
    const gone = new Set(deleted.map((n) => pathKey(path(n))));
    const shown = new Set(there.map(path));
    const i = nextStaying(names.map(path), new Set(deleted.map(path)), (p) => shown.has(p) && !isInAny(pathKey(p), gone));
    return i < 0 ? null : names[i];
  };
  assert.equal(next(["a", "b", "c", "d"], ["b"]), "c");
  assert.equal(next(["a", "b", "c", "d"], ["b", "d"]), "c"); // none below: the nearest above
  // A folder and what was in it, in search results.
  assert.equal(next(["proj", "proj\\proj.txt", "PROJ\\sub\\proj.md", "proj2"], ["proj"]), "proj2");
  assert.equal(next(["a", "proj", "proj\\proj.txt"], ["proj"]), "a");
  assert.equal(next(["proj", "proj\\proj.txt"], ["proj"]), null);
  assert.equal(next(["a", "b", "c", "d"], ["a", "d"]), "c"); // first and last
  assert.equal(next(["a", "b"], ["a", "b"]), null);
  // b was asked for too, but is still there.
  assert.equal(next(["a", "b", "c"], ["a"]), "b");
  assert.equal(next(["proj", "proj\\proj.txt", "z"], ["proj\\proj.txt"]), "z");
  // c went meanwhile; and a row deleted that was not in the list.
  assert.equal(next(["a", "b", "c", "d"], ["b"], ["a", "d"]), "d");
  assert.equal(next(["a", "b"], ["x"]), null);
});
