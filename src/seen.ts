/**
 * Runs `run` every `every` ms while the page is seen, never while it is hidden (in the tray, see
 * page_visible in resident.rs), and once when it is seen again. Returns what ends it.
 */
export function whileSeen(
  run: () => void,
  every: number,
  page: Pick<Document, "hidden"> & Pick<EventTarget, "addEventListener" | "removeEventListener"> = document,
): () => void {
  const seen = () => {
    if (!page.hidden) run();
  };
  const timer = setInterval(seen, every);
  page.addEventListener("visibilitychange", seen);
  return () => {
    clearInterval(timer);
    page.removeEventListener("visibilitychange", seen);
  };
}
