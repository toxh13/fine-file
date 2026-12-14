//! Permanent delete (Shift+Delete), done by the Windows shell: the same
//! confirmation, progress, retry and administrator prompts as in Explorer.
//! Only the UI calls it; plans, AI, MCP and Duplicates use the Recycle Bin.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::{Component, Path, PathBuf, Prefix};

use tauri::{AppHandle, State};
use windows::Win32::Foundation::{ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, E_ABORT, HWND};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::UI::Shell::{
    FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName, COPYENGINE_E_USER_CANCELLED,
    FILEOPERATION_FLAGS, FOFX_SHOWELEVATIONPROMPT,
};
use windows::core::HSTRING;

use crate::{blocking, drive_of, save_later, win, AppState, Shared, TrashResult};

const NOT_FULL: &str = "전체 경로가 아니라서 지우지 않았어요";
const ROOT: &str = "드라이브 전체는 지우지 않아요";
const ODD_NAME: &str = "이름이 점(.)이나 공백으로 끝나는 항목은 다른 항목으로 알아들을 수 있어서 지우지 않았어요";
const NOT_DELETED: &str = "영구 삭제를 하지 못했어요";

/// The path the shell is to get for `path`, or why it may not be deleted for
/// good. All but the dot parts is checked on that very value.
fn shell_path(path: &str) -> Result<PathBuf, &'static str> {
    // `\` as the only separator: the shell does not parse `/`.
    let plain = path.replace('/', "\\");
    // In a `\\?\` or `\\.\` path `/` is part of a name, not a separator.
    let verbatim = plain.starts_with(r"\\?\") || plain.starts_with(r"\\.\");
    // Before the path is built: building a `\\?\` path resolves `..` itself.
    let dots = plain.split('\\').any(|part| part == "." || part == "..");
    if dots || path.contains('\0') || (verbatim && path.contains('/')) {
        return Err(NOT_FULL);
    }
    let item: PathBuf = Path::new(&plain).components().collect();
    let drive_or_share = matches!(
        item.components().next(),
        Some(Component::Prefix(prefix)) if matches!(
            prefix.kind(),
            Prefix::Disk(_) | Prefix::VerbatimDisk(_) | Prefix::UNC(..) | Prefix::VerbatimUNC(..)
        )
    );
    if !drive_or_share || !item.is_absolute() {
        Err(NOT_FULL)
    } else if item.parent().is_none() {
        Err(ROOT)
    } else if !win::shell_can_name(&item) {
        Err(ODD_NAME)
    } else {
        Ok(item)
    }
}

/// Has the shell delete `items`, with its own dialogs over `owner`. The
/// calling thread must be a single-threaded apartment. Without FOF_ALLOWUNDO
/// in `flags` this is for good. The user cancelling is not an error.
pub(crate) fn shell_delete(owner: Option<HWND>, items: &[PathBuf], flags: FILEOPERATION_FLAGS) -> Result<(), String> {
    let failed = |e: windows::core::Error| format!("{NOT_DELETED} ({e})");
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).map_err(failed)?;
        op.SetOperationFlags(flags).map_err(failed)?;
        if let Some(owner) = owner {
            op.SetOwnerWindow(owner).map_err(failed)?;
        }
        let missing = [ERROR_FILE_NOT_FOUND.to_hresult(), ERROR_PATH_NOT_FOUND.to_hresult()];
        let mut asked = false;
        for path in items {
            let item: IShellItem = match SHCreateItemFromParsingName(&HSTRING::from(path.as_path()), None) {
                Ok(item) => item,
                // Gone already (a stale list): the others are still deleted.
                Err(e) if missing.contains(&e.code()) => continue,
                Err(e) => return Err(failed(e)),
            };
            op.DeleteItem(&item, None).map_err(failed)?;
            asked = true;
        }
        if !asked {
            return Ok(());
        }
        match op.PerformOperations() {
            Err(e)
                if ![COPYENGINE_E_USER_CANCELLED, ERROR_CANCELLED.to_hresult(), E_ABORT].contains(&e.code()) =>
            {
                Err(failed(e))
            }
            _ => Ok(()),
        }
    }
}

/// Deletes what may be deleted of `paths` on a thread of its own (the shell's
/// dialogs must not hold the UI thread) and looks at what is left.
fn purge(owner: Option<usize>, paths: Vec<String>, flags: FILEOPERATION_FLAGS) -> TrashResult {
    let mut failed = Vec::new();
    let mut asked = Vec::new();
    let mut missing = Vec::new();
    for p in paths {
        match shell_path(&p) {
            // Gone before the shell was asked: not something this call deleted.
            Ok(item) if is_gone(&item) => missing.push(p),
            Ok(item) => asked.push((p, item)),
            Err(why) => failed.push((p, why.to_string())),
        }
    }
    let items: Vec<PathBuf> = asked.iter().map(|(_, item)| item.clone()).collect();
    let shell = if items.is_empty() {
        Ok(())
    } else {
        std::thread::spawn(move || {
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
                .ok()
                .map_err(|e| format!("{NOT_DELETED} ({e})"))?;
            let done = shell_delete(owner.map(|h| HWND(h as *mut c_void)), &items, flags);
            unsafe { CoUninitialize() };
            done
        })
        .join()
        .unwrap_or_else(|_| Err(NOT_DELETED.into()))
    };
    TrashResult { missing, ..outcome(asked, failed, shell) }
}

/// Whether nothing is at `item`. A look that fails otherwise (no rights) does not count.
pub(crate) fn is_gone(item: &Path) -> bool {
    std::fs::symlink_metadata(win::verbatim(item)).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// Sorts what the shell was asked for (each path as given and as the shell got
/// it) by what is left. After an error, what is left has failed; without one
/// the user skipped or cancelled it, and it is in neither list. The shell's own
/// words are English, so they are not passed on.
fn outcome(asked: Vec<(String, PathBuf)>, mut failed: Vec<(String, String)>, shell: Result<(), String>) -> TrashResult {
    let mut moved = Vec::new();
    for (p, item) in asked {
        if is_gone(&item) {
            moved.push(p);
        } else if shell.is_err() {
            failed.push((p, NOT_DELETED.to_string()));
        }
    }
    TrashResult { moved, failed, missing: Vec::new() }
}

/// Deletes items for good, after Windows has asked the user. `moved` in the
/// answer holds the paths this call saw go, `missing` those gone before it.
#[tauri::command]
pub(crate) async fn delete_forever(
    window: tauri::WebviewWindow,
    app: AppHandle,
    paths: Vec<String>,
    state: State<'_, AppState>,
) -> Result<TrashResult, String> {
    // Here, not on the thread below: Tauri gets the handle from the UI thread and waits for it.
    let owner = window.hwnd().map_err(|e| format!("{NOT_DELETED}: {e}"))?.0 as usize;
    let shared: HashMap<String, Shared> =
        paths.iter().filter_map(|p| drive_of(p)).filter_map(|d| state.get(&d).map(|s| (d, s))).collect();
    let (done, changed) = blocking(move || {
        // No FOF_NOCONFIRMATION: Windows asks first. No FOF_ALLOWUNDO: for good.
        let done = purge(Some(owner), paths, FOFX_SHOWELEVATIONPROMPT);
        let mut changed = HashSet::new();
        for p in done.moved.iter().chain(&done.missing) {
            if let Some((d, s)) = drive_of(p).and_then(|d| shared.get(&d).map(|s| (d, s))) {
                let mut ix = s.write().unwrap();
                if let Some(n) = ix.find(p) {
                    ix.remove(n);
                    changed.insert(d);
                }
            }
        }
        (done, changed)
    })
    .await?;
    for d in changed {
        save_later(&app, d);
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Shell::{FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT};

    /// The tests answer for the user, so that no dialog blocks the run.
    const QUIET: FILEOPERATION_FLAGS = FILEOPERATION_FLAGS(FOF_NOCONFIRMATION.0 | FOF_SILENT.0 | FOF_NOERRORUI.0);

    /// A new folder in Temp; the tests delete nothing outside their own.
    fn temp(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ff-purge-{test}-{:016x}", win::random_u64()));
        std::fs::create_dir(&dir).unwrap();
        dir
    }

    fn text(path: &std::path::Path) -> String {
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn deletes_a_folder_for_good() {
        let dir = temp("folder");
        // A name no other item has, to look for in the Recycle Bin.
        let leaf = format!("ff-purged-{:016x}", win::random_u64());
        let folder = dir.join(&leaf);
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        std::fs::write(folder.join("sub").join("file.txt"), "x").unwrap();

        let done = purge(None, vec![text(&folder)], QUIET);

        assert!(done.failed.is_empty(), "{:?}", done.failed);
        assert_eq!(done.moved, vec![text(&folder)]);
        assert!(!folder.exists());
        let binned = trash::os_limited::list().unwrap();
        assert!(!binned.iter().any(|item| item.name.to_string_lossy() == leaf.as_str()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_name_ending_in_a_dot_is_refused() {
        let dir = temp("dot");
        let sibling = dir.join("abc");
        std::fs::write(&sibling, "keep").unwrap();
        let odd = format!("{}.", text(&sibling));

        let done = purge(None, vec![odd.clone()], QUIET);

        assert_eq!(done.failed, vec![(odd, ODD_NAME.to_string())]);
        assert!(done.moved.is_empty());
        assert_eq!(std::fs::read_to_string(&sibling).unwrap(), "keep");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Asks only for the refusal, so that no mistake here can reach the shell with a drive root.
    #[test]
    fn a_drive_root_and_a_relative_path_are_refused() {
        assert_eq!(shell_path(r"C:\"), Err(ROOT));
        assert_eq!(shell_path(r"\\server\share"), Err(ROOT));
        for relative in ["abc", r"a\b", "C:abc", r"\abc", ""] {
            assert_eq!(shell_path(relative), Err(NOT_FULL), "{relative}");
        }
        // The shell would resolve these to a folder further up, even to the drive itself.
        for up in [r"C:\a\..", r"C:\a\..\b"] {
            assert_eq!(shell_path(up), Err(NOT_FULL), "{up}");
        }
        assert_eq!(shell_path("C:\\a\0b"), Err(NOT_FULL));
        assert_eq!(shell_path(r"C:\a\abc."), Err(ODD_NAME));
    }

    // Only the check: none of these may ever reach the shell.
    #[test]
    fn a_verbatim_path_that_resolves_further_up_is_refused() {
        for up in [
            r"\\?\C:\x/../",
            r"\\?\C:\x/..\y",
            r"\\?\C:\x\..",
            r"\\?\C:\x\..\y",
            r"\\.\C:\x/../",
            "//?/C:/x/y",
        ] {
            assert_eq!(shell_path(up), Err(NOT_FULL), "{up}");
        }
    }

    #[test]
    fn only_drive_and_share_paths_without_dot_parts_are_taken() {
        for odd in [r"\\.\C:\a", r"\\?\Volume{00000000-0000-0000-0000-000000000000}\a", r"\\?\GLOBALROOT\a"] {
            assert_eq!(shell_path(odd), Err(NOT_FULL), "{odd}");
        }
        for dot in [r"C:\a\.", r"C:\a\.\", r"C:\a\.\b", "C:/a/.", r"\\?\C:\a\.", r"\\server\share\a\."] {
            assert_eq!(shell_path(dot), Err(NOT_FULL), "{dot}");
        }
        for (given, taken) in [
            (r"C:\a\b", r"C:\a\b"),
            ("C:/a/b/", r"C:\a\b"),
            (r"\\server\share\a", r"\\server\share\a"),
            (r"\\?\C:\a", r"\\?\C:\a"),
            (r"\\?\UNC\server\share\a", r"\\?\UNC\server\share\a"),
        ] {
            assert_eq!(shell_path(given).map(|p| text(&p)), Ok(taken.to_string()), "{given}");
        }
    }

    // No shell here: what is told after it failed with one item gone and one left.
    #[test]
    fn a_shell_error_is_told_by_what_is_left() {
        let dir = temp("outcome");
        let (gone, left) = (dir.join("gone"), dir.join("left"));
        std::fs::write(&left, "x").unwrap();
        let asked = || vec![(text(&gone), gone.clone()), (text(&left), left.clone())];

        let done = outcome(asked(), Vec::new(), Err("Some English words".into()));
        assert_eq!(done.moved, vec![text(&gone)]);
        assert_eq!(done.failed, vec![(text(&left), NOT_DELETED.to_string())]);

        // The user cancelled or skipped: what is left is in neither list.
        let done = outcome(asked(), Vec::new(), Ok(()));
        assert_eq!(done.moved, vec![text(&gone)]);
        assert!(done.failed.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Nothing is left to ask the shell for, so none is started.
    #[test]
    fn an_item_gone_beforehand_is_not_counted_as_deleted() {
        let dir = temp("missing");
        let gone = dir.join("gone");

        let done = purge(None, vec![text(&gone)], QUIET);

        assert_eq!(done.missing, vec![text(&gone)]);
        assert!(done.moved.is_empty() && done.failed.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `dir\target\keep.txt`, for a junction to point at.
    fn target_in(dir: &Path) -> PathBuf {
        let target = dir.join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("keep.txt"), "keep").unwrap();
        target
    }

    #[test]
    fn a_junction_is_deleted_and_its_target_stays() {
        let dir = temp("junction");
        let target = target_in(&dir);
        let link = dir.join("link");
        crate::ops::create_junction(&link, &target).unwrap();

        let done = purge(None, vec![text(&link)], QUIET);

        assert!(done.failed.is_empty(), "{:?}", done.failed);
        assert_eq!(done.moved, vec![text(&link)]);
        assert!(std::fs::symlink_metadata(&link).is_err());
        assert_eq!(std::fs::read_to_string(target.join("keep.txt")).unwrap(), "keep");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_junction_inside_a_deleted_folder_is_not_followed() {
        let dir = temp("nested");
        let target = target_in(&dir);
        let folder = dir.join("folder");
        std::fs::create_dir(&folder).unwrap();
        crate::ops::create_junction(&folder.join("link"), &target).unwrap();

        let done = purge(None, vec![text(&folder)], QUIET);

        assert!(done.failed.is_empty(), "{:?}", done.failed);
        assert_eq!(done.moved, vec![text(&folder)]);
        assert!(std::fs::symlink_metadata(&folder).is_err());
        assert_eq!(std::fs::read_to_string(target.join("keep.txt")).unwrap(), "keep");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
