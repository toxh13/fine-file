//! Permanent delete (Shift+Delete), done by the Windows shell: the same
//! confirmation, progress, retry and administrator prompts as in Explorer.
//! Only the UI calls it; plans, AI, MCP and Duplicates use the Recycle Bin.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::{Component, Path, PathBuf};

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

/// Why `path` may not be handed to the shell for deletion, if so.
fn why_refused(path: &str) -> Option<&'static str> {
    let p = Path::new(path);
    // The shell would read `..` as a folder further up, and stop at a NUL.
    if !p.is_absolute() || path.contains('\0') || p.components().any(|c| c == Component::ParentDir) {
        Some(NOT_FULL)
    } else if p.parent().is_none() {
        Some(ROOT)
    } else if !win::shell_can_name(p) {
        Some(ODD_NAME)
    } else {
        None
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

/// What became of the paths given to `purge`.
struct Purged {
    /// No longer there.
    gone: Vec<String>,
    /// Refused before the shell was asked, with the reason.
    failed: Vec<(String, String)>,
    /// An error from the shell; some items may be gone all the same.
    shell: Result<(), String>,
}

/// Deletes what may be deleted of `paths` on a thread of its own (the shell's
/// dialogs must not hold the UI thread) and looks at what is left.
fn purge(owner: Option<usize>, paths: Vec<String>, flags: FILEOPERATION_FLAGS) -> Purged {
    let mut failed = Vec::new();
    let mut asked = Vec::new();
    for p in paths {
        match why_refused(&p) {
            Some(why) => failed.push((p, why.to_string())),
            None => asked.push(p),
        }
    }
    // `\` as the only separator: the shell does not parse `/`.
    let items: Vec<PathBuf> = asked.iter().map(|p| Path::new(&p.replace('/', "\\")).components().collect()).collect();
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
    // What the user skipped or cancelled is still there, and is in neither list.
    let gone = asked
        .into_iter()
        .filter(|p| {
            std::fs::symlink_metadata(win::verbatim(Path::new(p)))
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        })
        .collect();
    Purged { gone, failed, shell }
}

/// Deletes items for good, after Windows has asked the user. `moved` in the
/// answer holds the paths that are no longer there.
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
        for p in &done.gone {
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
    done.shell?;
    Ok(TrashResult { moved: done.gone, failed: done.failed })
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

        assert_eq!(done.shell, Ok(()));
        assert!(done.failed.is_empty(), "{:?}", done.failed);
        assert_eq!(done.gone, vec![text(&folder)]);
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
        assert!(done.gone.is_empty());
        assert_eq!(std::fs::read_to_string(&sibling).unwrap(), "keep");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Asks only for the refusal, so that no mistake here can reach the shell with a drive root.
    #[test]
    fn a_drive_root_and_a_relative_path_are_refused() {
        assert_eq!(why_refused(r"C:\"), Some(ROOT));
        assert_eq!(why_refused(r"\\server\share"), Some(ROOT));
        for relative in ["abc", r"a\b", "C:abc", r"\abc", ""] {
            assert_eq!(why_refused(relative), Some(NOT_FULL), "{relative}");
        }
        // The shell would resolve these to a folder further up, even to the drive itself.
        for up in [r"C:\a\..", r"C:\a\..\b"] {
            assert_eq!(why_refused(up), Some(NOT_FULL), "{up}");
        }
        assert_eq!(why_refused("C:\\a\0b"), Some(NOT_FULL));
        assert_eq!(why_refused(r"C:\a\abc."), Some(ODD_NAME));
        assert_eq!(why_refused(r"C:\a\b"), None);
    }
}
