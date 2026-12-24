// What the window does about the app in the tray: the order of the calls after the question at the
// first close, and what the quick panel's wish comes to. Only modules without Tauri are imported, so
// Node's own test runner can run it (tests/).
import { folderTitle, parentOf, shown } from "./format.ts";

interface CloseCalls {
  save(): Promise<unknown>;
  hide(): Promise<unknown>;
  quit(): Promise<unknown>;
}

/**
 * Saves the answer to the question at the first close, and does it. Done also when saving fails (a
 * full disk): the user could not quit otherwise. The question comes again then at the next close.
 */
export async function answerClose(stay: boolean, calls: CloseCalls): Promise<void> {
  await calls.save().catch(() => {});
  await (stay ? calls.hide() : calls.quit());
}

/** What to open for a path the quick panel asked for: a folder, with a file selected in it, or why nothing opens. */
export function whatToShow(
  path: string,
  kind: "dir" | "file" | "gone",
  dialogOpen: boolean,
): { dir: string; file: string | null } | { refuse: string } {
  if (kind === "gone") return { refuse: `"${shown(folderTitle(path))}" 항목이 없어졌거나 옮겨졌어요` };
  // It is answered first, and takes the keys as long as it is there.
  if (dialogOpen) return { refuse: "열려 있는 창을 먼저 닫아 주세요. 그다음 다시 열면 돼요" };
  return kind === "file" ? { dir: parentOf(path) ?? path, file: path } : { dir: path, file: null };
}
