/**
 * How warm a size's cell is drawn, 0 to 1: its share of `total` (the folder shown, or the biggest
 * search result). By the square root, so the small shares most items have still differ to the eye.
 */
export function heat(size: number, total: number): number {
  if (!(size > 0) || !(total > 0)) return 0;
  return Math.min(1, Math.sqrt(size / total));
}
