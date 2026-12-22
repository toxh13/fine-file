import assert from "node:assert/strict";
import { test } from "node:test";
import { findTyped, keysOf, pageStep, typedKey } from "../src/listKeys.ts";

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
