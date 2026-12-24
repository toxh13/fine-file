/**
 * How far a size's bar is drawn, 0 to 1: its share of `total` (the folder shown, or the biggest
 * search result). As it is, not scaled: half the bar is half the folder.
 */
export function share(size: number, total: number): number {
  if (!(size > 0) || !(total > 0)) return 0;
  return Math.min(1, size / total);
}
