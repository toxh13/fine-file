// What the tray card and the quick panel say, and which answer they believe. Only modules without
// Tauri are imported, so Node's own test runner can run it (tests/).
import type { DriveInfo, JobInfo } from "../api";
import { isActive, progress } from "../jobs.ts";

const DOING: Record<JobInfo["op"], string> = {
  copy: "복사 중",
  move: "이동 중",
  relocate: "다른 드라이브로 옮기는 중",
  restore: "원래 자리로 되돌리는 중",
  link: "하드 링크로 합치는 중",
  unlink: "하드 링크를 푸는 중",
};

/** A plan runs or is undone. Its steps are not all jobs (to the Recycle Bin, compressing), so it has a line of its own. */
export const PLAN_LINE = "정리 계획 실행 중";

/** A job in one line: "복사 중 3개 · 64%", or that it waits for the user; null once it is over. */
export function jobLine(j: JobInfo): string | null {
  if (j.state === "waiting") return "확인이 필요해요: 이름이 겹치는 파일";
  if (j.state !== "running") return null;
  const items = j.total_items > 0 ? ` ${j.total_items.toLocaleString("ko-KR")}개` : "";
  const done = progress(j);
  return `${DOING[j.op]}${items}${done === null ? "" : ` · ${Math.floor(done * 100)}%`}`;
}

/** The jobs under way. One that waits for an answer goes nowhere until it is seen, so it comes first. */
export function activeJobs(jobs: JobInfo[]): JobInfo[] {
  const waits = (j: JobInfo) => Number(j.state === "waiting");
  return jobs.filter((j) => isActive(j.state)).sort((a, b) => waits(b) - waits(a));
}

/** How full a drive is, red over 90%; null for one that does not answer or has no size. */
export function driveUse(d: Pick<DriveInfo, "kind" | "total" | "free">): { percent: number; full: boolean } | null {
  if (d.kind === "unresponsive" || !(d.total > 0)) return null;
  const share = Math.min(1, Math.max(0, (d.total - d.free) / d.total)) * 100;
  return { percent: Math.round(share), full: share > 90 };
}

/** Numbers questions, so an answer is taken only while no newer question was asked. */
export function newestOnly() {
  let last = 0;
  return { next: () => ++last, is: (n: number) => n === last };
}

/** Where ↑ ↓ and PageUp PageDown move in a list of `count`; null for any other key, or an empty list. */
export function nextIndex(key: string, at: number, count: number, page = 8): number | null {
  const step = { ArrowDown: 1, ArrowUp: -1, PageDown: page, PageUp: -page }[key];
  if (step === undefined || count === 0) return null;
  return Math.max(0, Math.min(count - 1, at + step));
}
