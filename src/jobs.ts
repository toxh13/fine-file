// What the window and the tray popups both say about copies and moves. Types only are imported, so
// Node's own test runner can run it (tests/).
import type { JobInfo } from "./api";

export const isActive = (s: JobInfo["state"]) => s === "running" || s === "waiting";

/** Done fraction by bytes, by items when there are no bytes to count, null while unknown. */
export function progress(j: JobInfo): number | null {
  if (j.total_bytes > 0) return Math.min(1, j.done_bytes / j.total_bytes);
  if (j.total_items > 0) return Math.min(1, j.done_items / j.total_items);
  return null;
}
