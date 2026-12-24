import assert from "node:assert/strict";
import { test } from "node:test";
import { headline } from "../src/lockedText.ts";

const said = (over: Partial<Parameters<typeof headline>[0]>, picked = 1) =>
  headline({ users: 0, checked: 0, folders: 0, skipped: 0, links: 0, truncated: false, cut: false, ...over }, picked);

const PARTLY = "확인한 곳에서는 쓰는 프로그램을 찾지 못했어요";

test("programs found are counted, however far the check went", () => {
  assert.equal(said({ users: 2, checked: 1 }), "2개 프로그램이 쓰고 있어요");
  assert.equal(said({ users: 1, cut: true }), "1개 프로그램이 쓰고 있어요");
});

test("nobody, after a complete check, is said of what was picked", () => {
  assert.equal(said({ checked: 1 }), "지금 이 파일을 쓰는 프로그램이 없어요");
  assert.equal(said({ checked: 3, folders: 1 }), "지금 이 폴더를 쓰는 프로그램이 없어요");
  assert.equal(said({ folders: 1 }), "지금 이 폴더를 쓰는 프로그램이 없어요");
  assert.equal(said({ checked: 2 }, 2), "지금 이 항목들을 쓰는 프로그램이 없어요");
});

test("nobody, where not all was checked, is said of what was", () => {
  assert.equal(said({ checked: 32, folders: 9, cut: true }), PARTLY);
  assert.equal(said({ checked: 2000, folders: 1, truncated: true }), PARTLY);
  assert.equal(said({ checked: 1, skipped: 1 }, 2), PARTLY);
  assert.equal(said({ folders: 1, skipped: 1 }), PARTLY);
});

test("links left out among the items make it a partial answer", () => {
  assert.equal(said({ checked: 1, links: 1 }, 2), PARTLY);
  assert.equal(said({ folders: 1, links: 2 }, 3), PARTLY);
  assert.equal(said({ users: 1, checked: 1, links: 1 }, 2), "1개 프로그램이 쓰고 있어요");
  assert.equal(said({ links: 1 }), "링크가 가리키는 곳은 확인하지 않아요");
});

test("nothing checked says why", () => {
  assert.equal(said({ cut: true }), "시간이 모자라서 확인하지 못했어요. 다시 확인해 주세요");
  assert.equal(said({ cut: true, skipped: 1 }), "시간이 모자라서 확인하지 못했어요. 다시 확인해 주세요");
  assert.equal(said({ skipped: 1 }), "열 수 없는 항목이라 어떤 프로그램이 쓰는지 확인하지 못했어요");
  assert.equal(said({}), "링크가 가리키는 곳은 확인하지 않아요");
});
