import assert from "node:assert/strict";
import { test } from "node:test";
import type { JobInfo } from "../src/api.ts";
import { activeJobs, driveUse, jobLine, newestOnly, nextIndex } from "../src/tray/summary.ts";

const job = (over: Partial<JobInfo>): JobInfo => ({
  id: 1,
  op: "copy",
  state: "running",
  dest: "D:\\x",
  total_bytes: 1000,
  done_bytes: 649,
  total_items: 3,
  done_items: 1,
  current: null,
  speed_bps: 0,
  errors: [],
  ...over,
});

test("a running job says what it does, to how many, and how far it is", () => {
  assert.equal(jobLine(job({})), "복사 중 3개 · 64%");
  assert.equal(jobLine(job({ op: "move", total_items: 1200, done_bytes: 1000 })), "이동 중 1,200개 · 100%");
});

test("what is not known yet is left out", () => {
  assert.equal(jobLine(job({ total_bytes: 0, done_bytes: 0, total_items: 0, done_items: 0 })), "복사 중");
  // Empty files only: counted by items.
  assert.equal(jobLine(job({ total_bytes: 0, done_bytes: 0, total_items: 4, done_items: 1 })), "복사 중 4개 · 25%");
});

test("a job that waits for an answer says so in place of its progress", () => {
  assert.equal(jobLine(job({ state: "waiting" })), "확인이 필요해요: 이름이 겹치는 파일");
});

test("a job that is over has no line", () => {
  for (const state of ["done", "failed", "cancelled"] as const) assert.equal(jobLine(job({ state })), null);
});

test("jobs under way, one that waits for an answer first", () => {
  const list = [job({ id: 4 }), job({ id: 3, state: "done" }), job({ id: 2, state: "waiting" }), job({ id: 1 })];
  assert.deepEqual(activeJobs(list).map((j) => j.id), [2, 4, 1]);
  assert.deepEqual(list.map((j) => j.id), [4, 3, 2, 1]);
});

test("a drive's use, and the red over 90%", () => {
  assert.deepEqual(driveUse({ kind: "fixed", total: 200, free: 100 }), { percent: 50, full: false });
  assert.deepEqual(driveUse({ kind: "fixed", total: 100, free: 10 }), { percent: 90, full: false });
  assert.deepEqual(driveUse({ kind: "fixed", total: 100, free: 9 }), { percent: 91, full: true });
});

test("a drive that does not answer, or has no size, has no use to show", () => {
  assert.equal(driveUse({ kind: "unresponsive", total: 0, free: 0 }), null);
  assert.equal(driveUse({ kind: "network", total: 0, free: 0 }), null);
  assert.equal(driveUse({ kind: "fixed", total: Number.NaN, free: 0 }), null);
});

test("only the answer to the newest question is taken", () => {
  const asked = newestOnly();
  const first = asked.next();
  const second = asked.next();
  assert.equal(asked.is(first), false);
  assert.equal(asked.is(second), true);
  // The box was emptied, or the panel hidden: nobody waits any more.
  asked.next();
  assert.equal(asked.is(second), false);
});

test("the arrows stop at the ends", () => {
  assert.equal(nextIndex("ArrowDown", 0, 3), 1);
  assert.equal(nextIndex("ArrowDown", 2, 3), 2);
  assert.equal(nextIndex("ArrowUp", 0, 3), 0);
  assert.equal(nextIndex("ArrowDown", -1, 3), 0);
  assert.equal(nextIndex("PageDown", 0, 3), 2);
  assert.equal(nextIndex("a", 0, 3), null);
  assert.equal(nextIndex("ArrowDown", 0, 0), null);
});
