import type { DriveInfo } from "./api";
import { formatSize, timeAgo } from "./format.ts";

/** A card's "<how> · <when>", by the index's method ("sync": a quick sync of an MFT scan). */
const METHOD_SHORT: Record<string, string> = { mft: "MFT 스캔", sync: "동기화", walk: "일반 스캔" };

/** How and when a drive was scanned last. */
export function scanned(d: Pick<DriveInfo, "indexed" | "method" | "scanned_at">): string {
  return d.indexed ? `${METHOD_SHORT[d.method ?? ""] ?? "일반 스캔"} · ${timeAgo(d.scanned_at ?? 0)}` : "아직 스캔 안 함";
}

/** The tip of a card that is one line: what it does, and what the line has no room for. */
export function driveTip(does: string, d: Pick<DriveInfo, "kind" | "total" | "indexed" | "method" | "scanned_at">): string {
  const total = d.kind === "unresponsive" ? "" : `전체 ${formatSize(d.total)} · `;
  return `${does}\n${total}${scanned(d)}`;
}
