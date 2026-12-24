import assert from "node:assert/strict";
import { test } from "node:test";
import { driveTip } from "../src/driveTip.ts";

/** A FILETIME `hours` ago. */
const ago = (hours: number) => (Date.now() - hours * 3600_000 + 11644473600000) * 10000;
const GB = 1024 ** 3;

test("the one-line card's tip has what the line leaves out", () => {
  const d = { kind: "fixed", total: 465 * GB, indexed: true, method: "mft", scanned_at: ago(3) } as const;
  assert.equal(driveTip("열어요", d), "열어요\n전체 465 GB · MFT 스캔 · 3시간 전");
  assert.equal(driveTip("열어요", { ...d, method: "sync" }), "열어요\n전체 465 GB · 동기화 · 3시간 전");
});

test("a drive not scanned yet, or that does not answer, says that much", () => {
  const d = { kind: "fixed", total: 10 * GB, indexed: false, method: null, scanned_at: null } as const;
  assert.equal(driveTip("열어요", d), "열어요\n전체 10.0 GB · 아직 스캔 안 함");
  assert.equal(driveTip("열어요", { ...d, kind: "unresponsive", total: 0 }), "열어요\n아직 스캔 안 함");
});
