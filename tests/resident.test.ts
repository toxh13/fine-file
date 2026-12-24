import assert from "node:assert/strict";
import { test } from "node:test";
import { answerClose, whatToShow } from "../src/resident.ts";

/** The calls the answer makes, in order; the ones named in `fails` reject. */
const recorded = (...fails: string[]) => {
  const made: string[] = [];
  const call = (name: string) => async () => {
    made.push(name);
    if (fails.includes(name)) throw `${name} failed`;
  };
  return { made, calls: { save: call("save"), hide: call("hide"), quit: call("quit") } };
};

test("the answer is saved first, then done", async () => {
  const stay = recorded();
  await answerClose(true, stay.calls);
  assert.deepEqual(stay.made, ["save", "hide"]);
  const quit = recorded();
  await answerClose(false, quit.calls);
  assert.deepEqual(quit.made, ["save", "quit"]);
});

test("an answer that cannot be saved is done all the same", async () => {
  const stay = recorded("save");
  await answerClose(true, stay.calls);
  assert.deepEqual(stay.made, ["save", "hide"]);
  const quit = recorded("save");
  await answerClose(false, quit.calls);
  assert.deepEqual(quit.made, ["save", "quit"]);
});

test("a window that cannot be hidden says why", async () => {
  await assert.rejects(answerClose(true, recorded("hide").calls), (e) => e === "hide failed");
  await assert.rejects(answerClose(true, recorded("save", "hide").calls), (e) => e === "hide failed");
});

test("a folder opens, a file shows in its folder", () => {
  assert.deepEqual(whatToShow("D:\\a\\b", "dir", false), { dir: "D:\\a\\b", file: null });
  assert.deepEqual(whatToShow("D:\\a\\b.txt", "file", false), { dir: "D:\\a", file: "D:\\a\\b.txt" });
});

test("what is gone, or asked for behind an open dialog, opens nothing", () => {
  const refused = (r: ReturnType<typeof whatToShow>) => ("refuse" in r ? r.refuse : "");
  assert.match(refused(whatToShow("D:\\a\\b", "gone", false)), /"b".*없어졌거나/);
  assert.match(refused(whatToShow("D:\\a\\b", "gone", true)), /없어졌거나/);
  assert.match(refused(whatToShow("D:\\a\\b", "dir", true)), /먼저 닫아/);
});
