import assert from "node:assert/strict";
import { test } from "node:test";
import { hotkeyLabel, readHotkey } from "../src/hotkey.ts";

const press = (code: string, mods: string[] = []) =>
  readHotkey({
    code,
    ctrlKey: mods.includes("ctrl"),
    altKey: mods.includes("alt"),
    shiftKey: mods.includes("shift"),
    metaKey: mods.includes("win"),
  });
const refused = (r: ReturnType<typeof readHotkey>) => (r && "refuse" in r ? r.refuse : null);

test("a combination is named as the backend reads it", () => {
  assert.deepEqual(press("KeyF", ["ctrl", "alt"]), { hotkey: "Ctrl+Alt+F" });
  assert.deepEqual(press("Digit1", ["ctrl", "shift"]), { hotkey: "Ctrl+Shift+1" });
  assert.deepEqual(press("Space", ["win"]), { hotkey: "Super+Space" });
  assert.deepEqual(press("F9", ["alt"]), { hotkey: "Alt+F9" });
  assert.deepEqual(press("ArrowUp", ["ctrl", "alt"]), { hotkey: "Ctrl+Alt+ArrowUp" });
});

test("the keys held with it alone are not a combination yet", () => {
  for (const code of ["ControlLeft", "AltRight", "ShiftLeft", "MetaLeft"]) assert.equal(press(code, ["ctrl"]), null);
});

test("a combination without Ctrl, Alt or Win is refused, and why", () => {
  assert.match(refused(press("KeyF")) ?? "", /Ctrl, Alt, Win/);
  assert.match(refused(press("KeyF", ["shift"])) ?? "", /Ctrl, Alt, Win/);
  assert.match(refused(press("F5")) ?? "", /Ctrl, Alt, Win/);
});

test("keys Windows needs, and those with no name, are refused", () => {
  assert.match(refused(press("F4", ["alt"])) ?? "", /Alt \+ F4/);
  assert.ok(refused(press("CapsLock", ["ctrl"])));
  assert.ok(refused(press("Lang1", ["ctrl"])));
  assert.ok(refused(press("", ["ctrl"])));
});

test("shown as the keys are labelled", () => {
  assert.equal(hotkeyLabel("Ctrl+Alt+F"), "Ctrl + Alt + F");
  assert.equal(hotkeyLabel("Super+Space"), "Win + Space");
  assert.equal(hotkeyLabel("Ctrl+ArrowUp"), "Ctrl + ↑");
  assert.equal(hotkeyLabel("Ctrl+Backquote"), "Ctrl + `");
});

test("Ctrl with one ordinary key is left to the other programs", () => {
  for (const code of ["KeyC", "KeyV", "KeyX", "KeyZ", "KeyA", "KeyS", "Digit1", "Space", "Insert", "ArrowLeft", "NumpadAdd"]) {
    assert.match(refused(press(code, ["ctrl"])) ?? "", /다른 프로그램/, code);
  }
  for (const other of ["alt", "shift", "win"]) assert.equal(refused(press("KeyC", ["ctrl", other])), null, other);
  assert.deepEqual(press("F9", ["ctrl"]), { hotkey: "Ctrl+F9" });
});
