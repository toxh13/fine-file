// Where one was in a folder, for coming back to it: a tab's spots by history position, and the
// folder one came out of on the way up. Pure, so Node's own test runner can run it (tests/).
import { normalizePath, parentOf, pathKey } from "./format.ts";

/** What puts the items where they are: the view, the sort, the icons in a row (0 in the list). */
export type Layout = { view: string; sort: { key: string; desc: boolean }; columns: number };

/** How a folder was left: its layout, how far it was scrolled, the item in focus, those selected. */
export type Spot = Layout & { path: string; top: number; focus: string | null; selected: string[] };

/** Whether a scroll position taken in one layout shows the same items in the other. */
export function sameLayout(a: Layout, b: Layout): boolean {
  return a.view === b.view && a.sort.key === b.sort.key && a.sort.desc === b.sort.desc && a.columns === b.columns;
}

/** Keeps the spot of the entry being left; null (nothing to keep) drops the one it had. */
export function keepSpot(spots: Map<number, Spot>, pos: number, spot: Spot | null): void {
  if (spot) spots.set(pos, spot);
  else spots.delete(pos);
}

/** Drops the spots of the entry `from` and later: the history was cut there. */
export function cutSpots(spots: Map<number, Spot>, from: number): void {
  for (const pos of [...spots.keys()]) if (pos >= from) spots.delete(pos);
}

/** The spot of the entry `pos`; null when it has none, or that entry is another folder by now. */
export function spotAt(spots: Map<number, Spot>, pos: number, path: string): Spot | null {
  const spot = spots.get(pos);
  return spot && pathKey(spot.path) === pathKey(path) ? spot : null;
}

/** The folder right in `to` that leads down to `from`; null when `to` is not above `from`. */
export function childTowards(from: string, to: string): string | null {
  const above = pathKey(to);
  if (!above) return null;
  let child = normalizePath(from);
  for (let up = parentOf(child); up; up = parentOf(child)) {
    if (pathKey(up) === above) return child;
    child = up;
  }
  return null;
}
