// The folders the tabs stayed on last, for the quick panel. The window writes them and the panel
// reads them, so they are kept in the storage both pages share.
import { normalizePath, pathKey } from "./format.ts";

const RECENT_KEY = "fine-file.recent";

/** `list` with `path` first, once however it is written (case, a slash at its end), at most `max`. */
export function addRecent(list: string[], path: string, max = 6): string[] {
  const to = normalizePath(path);
  return to ? [to, ...withoutRecent(list, to)].slice(0, max) : list;
}

export function withoutRecent(list: string[], path: string): string[] {
  const key = pathKey(path);
  return list.filter((p) => pathKey(p) !== key);
}

export function readRecent(): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((p): p is string => typeof p === "string" && p !== "") : [];
  } catch {
    return [];
  }
}

function write(list: string[]) {
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(list));
  } catch {
    /* storage blocked: there are no recent folders then */
  }
}

export const saveRecent = (path: string) => write(addRecent(readRecent(), path));

/** Takes a folder that is gone off the list. */
export const dropRecent = (path: string) => write(withoutRecent(readRecent(), path));
