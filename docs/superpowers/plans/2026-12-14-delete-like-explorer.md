# Delete like Explorer Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task.

**Goal:** A blocked Recycle Bin delete says why (naming the program), and Shift+Delete deletes for good through the Windows shell.

**Architecture:** `trash_paths` words its failures with the existing `plans::why_not_recycled`, extended to name processes holding a folder. A new `delete_forever` command hands the paths to `IFileOperation` on its own STA thread, so Windows shows Explorer's own dialogs. The UI adds the key, the menu item and a failure dialog.

**Tech Stack:** Rust (Tauri 2, `windows` 0.61, `windows-sys` 0.59, `trash` 5), React/TypeScript.

**Spec:** `docs/superpowers/specs/2026-12-14-delete-like-explorer-design.md`

## Global Constraints

- Branch `fix/trash-failure-reasons` (builds on 7dad0a2). Do not push.
- Permanent delete is reachable only from the UI: never from plans, AI, MCP or Duplicates.
- Never kill the holding process. Leave `shellmenu`'s left-out "Delete" as is.
- Read-only views and drive roots refuse permanent delete, as they refuse trash.
- UI text is Korean in the app's existing tone (…어요).
- Tests delete only inside their own `Temp` folders.

## Review Focus

- Folder with >20,000 entries whose held subfolder sorts last (office-kit/.git): the holder is still named.
- User presses 취소 in the Windows confirm: nothing removed, no error toast, list unchanged.
- Partial delete (one file locked, the rest gone): the item stays listed and the folder reloads.
- A name ending in `.` or space: refused, the sibling the shell would take for it survives.
- Shift+Delete while typing in the address bar or search box, or with a dialog open: ignored.

---

### Task 1: Say why the Recycle Bin refused, and who holds it

**Files:**
- Modify: `src-tauri/src/win.rs` (new fn), `src-tauri/src/plans.rs` (`why_not_recycled` becomes `pub(crate)`), `src-tauri/src/lib.rs` (`trash_paths`)
- Test: the `tests` modules of `win.rs` and `plans.rs`

**Interfaces:**
- Produces: `win::holders(path: &Path) -> Vec<String>`: exe file names (e.g. `orca-sidecar.exe`) of other processes with a handle on this file or folder itself; own PID left out; deduplicated; empty on any error. Uses `NtQueryInformationFile`, class 47 (`FileProcessIdsUsingFileInformation`), handle opened with `FILE_READ_ATTRIBUTES`, full sharing, `FILE_FLAG_BACKUP_SEMANTICS`; names via `QueryFullProcessImageNameW`.
- Produces: `plans::why_not_recycled(path: &Path) -> Option<String>`.

- [ ] **Step 1:** Failing tests. `win.rs`: spawn `cmd /c ping -n 30 127.0.0.1` with `current_dir` set to a Temp subfolder `held`; assert `holders(&held)` contains a name equal to `cmd.exe` or `PING.EXE` (case-insensitive); kill the child. `plans.rs`: same child with cwd `top\z\held`; assert `why_not_recycled(&top)` starts with `TRASH_IN_USE` and contains `held` and `cmd.exe`/`PING.EXE`.
- [ ] **Step 2:** Run `cargo test --manifest-path src-tauri/Cargo.toml holders` and `... why_not` — expect FAIL.
- [ ] **Step 3:** Implement. In `why_not_recycled`, when the existing probe finds nothing, do a second **breadth-first** pass over directories only (the item itself first, links not followed, at most `WHY_LOOKS` directories, stop when `closing()`), and report the first directory with holders. Format when holders are known: `{TRASH_IN_USE} — {names joined ", "}: {path}`; when the first probe finds a held file, add that file's holders the same way.
- [ ] **Step 4:** In `trash_paths`, map a `trash::delete` error to `why_not_recycled(p).unwrap_or_else(|| NOT_RECYCLED.into())` (no English shell text), with `NOT_RECYCLED` from `plans`. Also treat "Ok but the path still exists" as that failure.
- [ ] **Step 5:** `cargo test --manifest-path src-tauri/Cargo.toml` — all pass. Commit `trash: say why the bin refused, and which program holds it`.

### Task 2: `delete_forever` through the Windows shell

**Files:**
- Create: `src-tauri/src/purge.rs`
- Modify: `src-tauri/src/lib.rs` (`mod purge;`, register command)

**Interfaces:**
- Produces: command `delete_forever(window, app, paths: Vec<String>, state) -> Result<TrashResult, String>` where `moved` = paths that no longer exist afterwards and `failed` = `(path, reason)` for paths refused before the shell was asked. Items still there after the shell (user cancelled or skipped) appear in neither.
- Produces: `purge::shell_delete(owner: Option<HWND>, items: &[PathBuf], flags: FILEOPERATION_FLAGS) -> Result<(), String>`; the command passes `FOFX_SHOWELEVATIONPROMPT` only (no `FOF_ALLOWUNDO`, no `FOF_NOCONFIRMATION`); tests add `FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI`.

- [ ] **Step 1:** Failing tests in `purge.rs`: `deletes_a_folder_for_good` (gone, and `trash::os_limited::list()` has no item with that original path); `a_name_ending_in_a_dot_is_refused` (sibling `abc` survives `abc.`); `a_drive_root_and_a_relative_path_are_refused`.
- [ ] **Step 2:** Run `cargo test --manifest-path src-tauri/Cargo.toml purge` — expect FAIL.
- [ ] **Step 3:** Implement. Refuse per path: not absolute, no parent (root), `!win::shell_can_name`. Run `shell_delete` on a dedicated `std::thread` with `CoInitializeEx(COINIT_APARTMENTTHREADED)` (never the main thread), owner = the calling window's HWND. `PerformOperations` failing because the user cancelled is not an error. Update the index for gone paths as `trash_paths` does, and `save_later`.
- [ ] **Step 4:** Tests pass. Commit `delete: permanent delete through the Windows shell`.

### Task 3: Key, menu, failure dialog, README

**Files:**
- Modify: `src/api.ts`, `src/Explorer.tsx`, `src/Help.tsx`, `README.md`

**Interfaces:**
- Consumes: `delete_forever`, `TrashResult`.
- Produces: `api.deleteForever(paths: string[]) => invoke<TrashResult>("delete_forever", { paths })`.

- [ ] **Step 1:** `doDelete(items, forever: boolean)` replaces `doTrash`, keeping the `trashLock`, focus and reload behaviour. Always reload after a permanent delete, also when nothing was fully removed.
- [ ] **Step 2:** `Delete` (no Shift) → existing trash confirm. `Shift+Delete` → `doDelete(selected, true)` with no in-app confirm (Windows asks), under the same guards as `Delete` (typing, dialog, readOnly, trashLock).
- [ ] **Step 3:** Context menus: `영구 삭제 (Shift+Delete)` under `휴지통으로 이동`, same disabled rule.
- [ ] **Step 4:** When trash returns `failed`, show a modal (not toasts) listing up to 5 `name: reason` lines plus `외 N개`, buttons `다시 시도`, `영구 삭제…`, `닫기` (autofocus `닫기`). The two actions apply to the failed paths only. It counts as an open dialog for keyboard guards.
- [ ] **Step 5:** README line 48 becomes: Delete goes to the Recycle Bin; Shift+Delete / "영구 삭제" deletes for good after Windows asks; plans, AI, MCP and duplicate cleanup only ever use the Recycle Bin. Add `Shift+Delete | 영구 삭제` to the key table and the Help entry.
- [ ] **Step 6:** `npm run build` passes. Commit `ui: Shift+Delete, and a dialog for what the bin refused`.
