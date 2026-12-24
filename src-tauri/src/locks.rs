//! "사용 중인 프로그램 찾기": which programs have a file, or the files in a
//! folder, open, as Windows's Restart Manager tells it. It only looks: nothing
//! here ends a program or asks one to close (no RmShutdown, no RmRestart).

use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::null;

use serde::Serialize;
use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SEM_TIMEOUT, ERROR_SUCCESS};
use windows_sys::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources, RmStartSession,
};

use crate::{ops, win};

/// Files looked at for one question. A folder with more is answered for its
/// first ones, and the answer says so.
const MOST_FILES: usize = 2_000;
/// The longest name Restart Manager takes, `\\?\` counted in.
const LONGEST_NAME: usize = 259;
/// Tries at a list of programs that grows while it is read.
const LIST_TRIES: usize = 8;
/// Restart Manager sessions for one question, one after another: a list it
/// refuses is asked about again in halves, and this is where that ends.
const MOST_SESSIONS: usize = 200;

const THIS_APP: &str = "fine-file (이 앱)";
const UNKNOWN: &str = "이름을 알 수 없는 프로그램";
const NO_ANSWER: &str = "Windows가 사용 중인 프로그램을 알려 주지 않았어요. 잠시 후 다시 확인해 주세요";

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct User {
    pub pid: u32,
    pub name: String,
    pub service: bool,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Usage {
    /// Each program once, by name.
    pub users: Vec<User>,
    /// Files the answer is about.
    pub checked: u32,
    /// Files and folders this account may not open: who uses them is not known.
    pub skipped: u32,
    /// There were more than MOST_FILES files; the rest was not looked at.
    pub truncated: bool,
}

/// The programs with any of `paths`, or of the files in them, open. Reads the
/// disk: not for the UI thread.
pub fn who_uses(paths: &[String]) -> Result<Usage, String> {
    let found = files_of(paths)?;
    let mut answer = Answer { skipped: found.skipped, ..Answer::default() };
    let mut named = Vec::new();
    for file in &found.files {
        match rm_name(file) {
            Some(name) => named.push((file.as_path(), name)),
            None => answer.ask_file(file),
        }
    }
    answer.ask_all(&named)?;
    let mut users: Vec<User> = answer.users.into_values().collect();
    users.sort_by_cached_key(|u| (u.name.to_lowercase(), u.pid));
    Ok(Usage {
        users,
        checked: (found.files.len() - answer.unknown) as u32,
        skipped: (answer.skipped + answer.unknown) as u32,
        truncated: found.truncated,
    })
}

#[derive(Default)]
struct Found {
    files: Vec<PathBuf>,
    skipped: usize,
    truncated: bool,
}

impl Found {
    /// Takes a file in; false once there is no room for it.
    fn add(&mut self, file: PathBuf, refused: &mut usize) -> bool {
        if self.files.len() + *refused >= MOST_FILES {
            self.truncated = true;
            return false;
        }
        // Restart Manager has no answer about any file of a list with one that
        // this account may not open: those are told apart first.
        match win::open_to_ask(&file) {
            Ok(_) => self.files.push(file),
            // Gone since its folder was read.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => *refused += 1,
        }
        true
    }
}

/// The files among `paths` first, then those in the folders, the nearest
/// first. Links are not followed: what they lead to is somewhere else. The walk
/// ends at the first file there is no room for.
fn files_of(paths: &[String]) -> Result<Found, String> {
    let mut found = Found::default();
    let mut refused = 0;
    let mut folders_refused = 0;
    let mut seen = HashSet::new();
    let mut todo = VecDeque::new();
    let mut room = true;
    for path in paths.iter().map(PathBuf::from) {
        let kind = match std::fs::symlink_metadata(win::verbatim(&path)) {
            Ok(m) => m.file_type(),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                refused += 1;
                continue;
            }
            Err(e) => {
                let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
                return Err(format!("{name}: {}", ops::reason(&e)));
            }
        };
        if kind.is_symlink() || !seen.insert(path.clone()) {
            continue;
        }
        if kind.is_dir() {
            todo.push_back(path);
        } else {
            room = room && found.add(path, &mut refused);
        }
    }
    'walk: while let Some(at) = todo.pop_front() {
        if !room {
            break;
        }
        let Ok(list) = std::fs::read_dir(win::verbatim(&at)) else {
            folders_refused += 1;
            continue;
        };
        for entry in list.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            let path = at.join(entry.file_name());
            // std takes a junction for a link too.
            if kind.is_symlink() || !seen.insert(path.clone()) {
                continue;
            }
            if kind.is_dir() {
                todo.push_back(path);
            } else if !found.add(path, &mut refused) {
                break 'walk;
            }
        }
    }
    found.skipped = refused + folders_refused;
    Ok(found)
}

/// `path` as Restart Manager is given it, or None when it is too long for it.
/// With `\\?\` in front where that fits, so a name that ends in a dot is that
/// very name.
fn rm_name(path: &Path) -> Option<Vec<u16>> {
    let fits = |name: &Vec<u16>| name.len() <= LONGEST_NAME + 1;
    let plain = || path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    Some(win::wide_path(path)).filter(fits).or_else(|| Some(plain()).filter(|n| fits(n) && win::shell_can_name(path)))
}

#[derive(Default)]
struct Answer {
    users: HashMap<u32, User>,
    skipped: usize,
    /// Files nothing could be learned about after all.
    unknown: usize,
    sessions: usize,
}

impl Answer {
    /// Asks about all of `files` at once; when Windows refuses the list, about
    /// each half of it, so one odd file costs the answer about itself only.
    fn ask_all(&mut self, files: &[(&Path, Vec<u16>)]) -> Result<(), String> {
        if files.is_empty() {
            return Ok(());
        }
        self.sessions += 1;
        if self.sessions > MOST_SESSIONS {
            return Err(NO_ANSWER.into());
        }
        match programs_using(files.iter().map(|(_, name)| name.as_slice())) {
            Ok(programs) => {
                for p in programs {
                    let pid = p.Process.dwProcessId;
                    // Without administrator rights a service comes as RmCritical (one
                    // this account may not stop), not RmService: its name tells.
                    let service = p.strServiceShortName[0] != 0;
                    self.users.insert(pid, user(pid, &text(&p.strAppName), service));
                }
                Ok(())
            }
            Err(Refused::Session(code)) => Err(format!("{NO_ANSWER} (오류 {code})")),
            Err(Refused::Files) if files.len() == 1 => {
                self.ask_file(files[0].0);
                Ok(())
            }
            Err(Refused::Files) => {
                let (one, other) = files.split_at(files.len() / 2);
                self.ask_all(one)?;
                self.ask_all(other)
            }
        }
    }

    /// Asks the file system about one file Restart Manager does not take. It
    /// knows no more of a program than its process, and leaves this app out.
    fn ask_file(&mut self, file: &Path) {
        let Some(pids) = win::holder_pids(file) else {
            self.unknown += 1;
            return;
        };
        for pid in pids {
            self.users.entry(pid).or_insert_with(|| user(pid, "", false));
        }
    }
}

fn user(pid: u32, app: &str, service: bool) -> User {
    let name = if pid == std::process::id() { THIS_APP.into() } else { shown_name(app, win::program_file(pid).as_deref()) };
    User { pid, name, service }
}

/// The name a program goes by, with its file's name where that says more.
fn shown_name(app: &str, file: Option<&str>) -> String {
    match (app.trim(), file) {
        ("", None) => UNKNOWN.into(),
        ("", Some(file)) => file.into(),
        (app, Some(file)) if app.to_lowercase() != file.to_lowercase() => format!("{app} ({file})"),
        (app, _) => app.into(),
    }
}

/// The text of a fixed buffer, up to its NUL.
fn text(buffer: &[u16]) -> String {
    String::from_utf16_lossy(buffer.split(|&c| c == 0).next().unwrap_or_default())
}

enum Refused {
    /// Something about the files (one too long, one it may not open).
    Files,
    /// Nothing to do with them: asking about fewer would not help.
    Session(u32),
}

/// A Restart Manager session, ended however its use ends (a panic too): a user
/// has 64 of them.
struct Session(u32);

impl Session {
    fn start() -> Result<Session, u32> {
        let mut session = 0;
        // Written by Windows, with a NUL at the end.
        let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
        match unsafe { RmStartSession(&mut session, 0, key.as_mut_ptr()) } {
            ERROR_SUCCESS => Ok(Session(session)),
            code => Err(code),
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { RmEndSession(self.0) };
    }
}

/// The programs using any of `names`, each NUL-terminated.
fn programs_using<'a>(names: impl Iterator<Item = &'a [u16]>) -> Result<Vec<RM_PROCESS_INFO>, Refused> {
    let names: Vec<*const u16> = names.map(<[u16]>::as_ptr).collect();
    let session = Session::start().map_err(Refused::Session)?;
    let code = unsafe { RmRegisterResources(session.0, names.len() as u32, names.as_ptr(), 0, null(), 0, null()) };
    if code != ERROR_SUCCESS {
        return Err(Refused::Files);
    }
    let mut room = 16u32;
    for _ in 0..LIST_TRIES {
        let mut list: Vec<RM_PROCESS_INFO> = vec![unsafe { std::mem::zeroed() }; room as usize];
        // In: the room there is. Out: how many are in the list, and how many there are.
        let (mut count, mut needed, mut reasons) = (room, 0, 0);
        match unsafe { RmGetList(session.0, &mut needed, &mut count, list.as_mut_ptr(), &mut reasons) } {
            ERROR_SUCCESS => {
                list.truncate(count as usize);
                return Ok(list);
            }
            // With some to spare: more may have opened a file by the next try.
            ERROR_MORE_DATA => room = needed.max(room).saturating_add(16),
            ERROR_SEM_TIMEOUT => return Err(Refused::Session(ERROR_SEM_TIMEOUT)),
            _ => return Err(Refused::Files),
        }
    }
    Err(Refused::Session(ERROR_MORE_DATA))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win;
    use std::fs::{self, File};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    struct Temp(PathBuf);

    impl Temp {
        fn new(tag: &str) -> Temp {
            let dir = std::env::temp_dir().join(format!("ff-locks-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(win::verbatim(&dir));
            fs::create_dir_all(&dir).unwrap();
            // Restart Manager is asked about the names as they are on disk.
            Temp(PathBuf::from(win::long_path(&dir.to_string_lossy())))
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }

        fn folder(&self, name: &str) -> PathBuf {
            let dir = self.path(name);
            fs::create_dir_all(win::verbatim(&dir)).unwrap();
            dir
        }

        /// A file this process holds open for as long as the handle lives.
        fn held(&self, name: &str) -> (PathBuf, File) {
            let at = self.path(name);
            let file = File::create(win::verbatim(&at)).unwrap();
            (at, file)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(win::verbatim(&self.0));
        }
    }

    fn ask(paths: &[&Path]) -> Usage {
        let paths: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        who_uses(&paths).unwrap()
    }

    fn me(usage: &Usage) -> usize {
        usage.users.iter().filter(|u| u.pid == std::process::id()).count()
    }

    #[test]
    fn a_file_held_open_lists_its_program_until_it_is_closed() {
        let t = Temp::new("held");
        let (at, file) = t.held("a.txt");
        let usage = ask(&[&at]);
        assert_eq!((me(&usage), usage.checked, usage.skipped, usage.truncated), (1, 1, 0, false));
        let user = usage.users.iter().find(|u| u.pid == std::process::id()).unwrap();
        assert_eq!((user.name.as_str(), user.service), (THIS_APP, false));
        drop(file);
        assert_eq!(ask(&[&at]), Usage { checked: 1, ..Usage::default() });
    }

    #[test]
    fn a_folder_lists_who_holds_a_file_deep_in_it_once() {
        let t = Temp::new("folder");
        t.folder(r"in\deeper");
        let (_, _one) = t.held(r"in\deeper\a.txt");
        let (two_at, _two) = t.held(r"in\b.txt");
        fs::write(t.path(r"in\free.txt"), "x").unwrap();
        let usage = ask(&[&t.path("in")]);
        assert_eq!((me(&usage), usage.checked), (1, 3));
        // A file asked about beside the folder it is in counts once.
        assert_eq!(ask(&[&t.path("in"), &two_at]).checked, 3);
    }

    #[test]
    fn a_program_of_its_own_is_named() {
        let t = Temp::new("other");
        let at = t.path("a.txt");
        fs::write(&at, "x").unwrap();
        let holding = win::tests::Holding::watcher(&at);
        let usage = ask(&[&at]);
        let user = usage.users.iter().find(|u| u.pid == holding.pid()).expect("the program holding it");
        // This test program again, in a process of its own.
        let program = std::env::current_exe().unwrap();
        assert!(user.name.contains(&*program.file_name().unwrap().to_string_lossy()), "{}", user.name);
        drop(holding);
        assert!(ask(&[&at]).users.is_empty());
    }

    #[test]
    fn no_more_than_the_cap_is_looked_at() {
        let t = Temp::new("cap");
        for i in 0..MOST_FILES {
            File::create(t.path(&format!("{i}.txt"))).unwrap();
        }
        let usage = ask(&[&t.0]);
        assert_eq!((usage.checked, usage.truncated), (2_000, false));
        File::create(t.path("one more.txt")).unwrap();
        let began = std::time::Instant::now();
        let usage = ask(&[&t.0]);
        eprintln!("2,000 files: {:?}", began.elapsed());
        assert_eq!((usage.checked, usage.truncated), (2_000, true));
        // What was picked itself comes before what is found in a folder.
        let (at, _file) = t.held("zz.txt");
        assert_eq!(me(&ask(&[&t.0, &at])), 1);
    }

    #[test]
    fn a_missing_path_is_an_error() {
        let t = Temp::new("missing");
        let gone = t.path("gone.txt").to_string_lossy().into_owned();
        assert_eq!(who_uses(&[gone]), Err("gone.txt: 찾을 수 없어요".into()));
    }

    #[test]
    fn links_are_not_followed() {
        let t = Temp::new("links");
        t.folder("real");
        t.folder("asked");
        let (_, _file) = t.held(r"real\a.txt");
        let link = t.path(r"asked\link");
        let made = Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(t.path("real")).output();
        assert!(made.is_ok_and(|o| o.status.success()));
        assert_eq!(ask(&[&t.path("asked")]), Usage::default());
        assert_eq!(ask(&[&link]), Usage::default());
        assert_eq!(me(&ask(&[&t.path("real")])), 1);
    }

    /// Restart Manager refuses names from 260 characters on, and with them all it was given.
    #[test]
    fn a_long_path_does_not_hide_the_others() {
        let t = Temp::new("long");
        let deep = t.folder(&[["d"; 100].concat(), ["e"; 100].concat(), ["f"; 100].concat()].join("\\"));
        let long = deep.join("long.txt");
        fs::write(win::verbatim(&long), "x").unwrap();
        let (_, _file) = t.held("short.txt");
        let usage = ask(&[&t.0]);
        assert_eq!((me(&usage), usage.checked, usage.skipped), (1, 2, 0));
        let holding = win::tests::Holding::watcher(&long);
        assert!(ask(&[&t.0]).users.iter().any(|u| u.pid == holding.pid()));
    }

    /// Where the print spooler is off, nothing is learned here.
    #[test]
    fn a_service_is_told_from_a_program() {
        let usage = ask(&[Path::new(r"C:\Windows\System32\spoolsv.exe")]);
        assert!(usage.users.iter().all(|u| u.service), "{:?}", usage.users);
    }

    /// Names on both sides of the length where `\\?\` no longer fits.
    #[test]
    fn names_around_the_length_limit_are_found() {
        let t = Temp::new("limit");
        for length in 254..=259 {
            let name = "n".repeat(length - t.0.as_os_str().len() - 1);
            let (at, _file) = t.held(&name);
            assert_eq!(me(&ask(&[&at])), 1, "{length}");
        }
    }

    #[test]
    fn a_name_that_ends_in_a_dot_is_that_very_file() {
        let t = Temp::new("dot");
        let (at, _file) = t.held("a.");
        fs::write(t.path("a"), "x").unwrap();
        assert_eq!(me(&ask(&[&at])), 1);
        assert_eq!(me(&ask(&[&t.path("a")])), 0);
    }

    /// One file it may not open makes Restart Manager refuse the whole list.
    #[test]
    fn a_file_without_rights_does_not_hide_the_others() {
        let t = Temp::new("rights");
        let (denied, _denied) = t.held("denied.txt");
        let (_, _file) = t.held("open.txt");
        let acl = |args: &[&str]| assert!(Command::new("icacls").arg(&denied).args(args).output().unwrap().status.success());
        acl(&["/deny", "*S-1-1-0:(F)"]);
        let (all, alone) = (ask(&[&t.0]), ask(&[&denied]));
        acl(&["/remove:d", "*S-1-1-0"]);
        assert_eq!((me(&all), all.checked, all.skipped), (1, 1, 1));
        assert_eq!(alone, Usage { skipped: 1, ..Usage::default() });
    }

    /// Restart Manager gives a user 64 sessions at a time.
    #[test]
    fn every_session_is_ended() {
        let t = Temp::new("sessions");
        let (at, _file) = t.held("a.txt");
        for _ in 0..80 {
            assert_eq!(me(&ask(&[&at])), 1);
        }
    }

    #[test]
    fn the_program_file_is_named_when_it_says_more() {
        assert_eq!(shown_name("Windows 탐색기", Some("explorer.exe")), "Windows 탐색기 (explorer.exe)");
        assert_eq!(shown_name("PING.EXE", Some("ping.exe")), "PING.EXE");
        assert_eq!(shown_name("", Some("tool.exe")), "tool.exe");
        assert_eq!(shown_name("Tool", None), "Tool");
        assert_eq!(shown_name("", None), UNKNOWN);
    }
}
