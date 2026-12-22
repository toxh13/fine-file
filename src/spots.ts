// Where one was in a folder, for coming back to it: a tab's spots by history position, and the
// folder one came out of on the way up. Pure, so Node's own test runner can run it (tests/).
import { normalizePath, parentOf, pathKey } from "./format.ts";

/** How a folder was left: its view, how far it was scrolled, the item in focus, those selected. */
export type Spot = { path: string; view: string; top: number; focus: string | null; selected: string[] };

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
