//! "사용 중인 프로그램 찾기": which programs have a file, or the files in a
//! folder, open, as Windows's Restart Manager tells it, and which have a folder
//! itself open, as the file system does. It only looks: nothing here ends a program or asks one to close (no RmShutdown, no RmRestart).

use std::collections::{HashMap, HashSet};
use std::fs::{DirEntry, FileType};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use serde::Serialize;
use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SEM_TIMEOUT, ERROR_SUCCESS};
use windows_sys::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources, RmStartSession,
};

use crate::{ops, plans, win};

/// Files looked at for one question. A folder with more is answered for its
/// first ones, and the answer says so.
const MOST_FILES: usize = 2_000;
/// Folders walked for one question.
const MOST_FOLDERS: usize = 2_000;
/// About how long an answer takes at most. Who holds a folder takes Windows
/// tens of milliseconds, a file in use as well: a big tree is answered for
/// what is nearest.
const ASK_TIME: Duration = Duration::from_millis(2_700);
const HOLDERS_THREADS: usize = 8;
/// The longest name Restart Manager takes, `\\?\` counted in.
const LONGEST_NAME: usize = 259;
/// Tries at a list of programs that grows while it is read.
const LIST_TRIES: usize = 8;
/// Files in one list for Restart Manager: from, to, and the time in which a
/// list is answered for the next one to be longer.
const SHORT_LIST: usize = 4;
const LONG_LIST: usize = 128;
const QUICK_LIST: Duration = Duration::from_millis(150);
/// Restart Manager sessions for one list, one after another: a list it
/// refuses is asked about again in halves, and this is where that ends.
const MOST_SESSIONS: usize = 50;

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
    /// Folders asked about themselves, the nearest first.
    pub folders: u32,
    /// Files and folders this account may not open: who uses them is not known.
    pub skipped: u32,
    /// There were more than MOST_FILES files or MOST_FOLDERS folders; the rest
    /// was not looked at.
    pub truncated: bool,
    /// The time was up before all was looked at; `checked` and `folders` say
    /// how much was.
    pub cut: bool,
}

/// The programs with any of `paths`, or of what is in them, open. Reads the
/// disk: not for the UI thread.
pub fn who_uses(paths: &[String]) -> Result<Usage, String> {
    who_uses_within(paths, ASK_TIME)
}

/// A third of `time` each at most for the walk, Restart Manager and the
/// holders of folders; what one leaves the next has too.
fn who_uses_within(paths: &[String], time: Duration) -> Result<Usage, String> {
    let began = Instant::now();
    let mut found = Found { end: Some(began + time / 3), ..Found::default() };
    found.walk(paths)?;
    let mut answer = Answer::default();
    let mut named = Vec::new();
    for file in &found.files {
        match rm_name(file) {
            Some(name) => named.push((file.clone(), name)),
            None => answer.odd.push(file.clone()),
        }
    }
    answer.ask_manager(named, began + time * 2 / 3)?;
    let folders = answer.ask_holders(&found, began + time);
    let mut users: Vec<User> = answer.users.into_values().collect();
    users.sort_by_cached_key(|u| (u.name.to_lowercase(), u.pid));
    Ok(Usage {
        users,
        checked: found.files.len().saturating_sub(answer.unknown_files + answer.files_left) as u32,
        folders: folders as u32,
        skipped: (found.refused_files + found.refused_folders + answer.unknown_files + answer.unknown_folders) as u32,
        truncated: found.truncated,
        cut: found.cut || answer.files_left > 0 || folders < found.folders.len(),
    })
}

struct Folder {
    path: PathBuf,
    /// Its listing was refused: it is counted already.
    refused: bool,
}

#[derive(Default)]
struct Found {
    files: Vec<PathBuf>,
    /// In the order they are asked about: those picked, then the nearest.
    folders: Vec<Folder>,
    /// How many of `folders` were picked themselves.
    picked: usize,
    refused_files: usize,
    refused_folders: usize,
    truncated: bool,
    /// When the walk is to end, and whether it did for that.
    end: Option<Instant>,
    cut: bool,
    seen: HashSet<PathBuf>,
}

impl Found {
    /// The files among `paths` first, then what is in the folders, the nearest
    /// first. Links are not followed: what they lead to is somewhere else. The
    /// walk ends at the first file there is no room for, when its time is up, or
    /// as the app closes; folders there is no room for are left out.
    fn walk(&mut self, paths: &[String]) -> Result<(), String> {
        let mut room = true;
        for path in paths.iter().map(PathBuf::from) {
            let kind = match std::fs::symlink_metadata(win::verbatim(&path)) {
                Ok(m) => m.file_type(),
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    self.refused_files += 1;
                    continue;
                }
                Err(e) => {
                    let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
                    return Err(format!("{name}: {}", ops::reason(&e)));
                }
            };
            room = self.take(path, kind) && room;
        }
        self.picked = self.folders.len();
        let mut at = 0;
        while room && at < self.folders.len() && !plans::closing() {
            let folder = self.folders[at].path.clone();
            match std::fs::read_dir(win::verbatim(&folder)) {
                Ok(list) => room = self.read(at, &folder, list),
                Err(_) => self.refuse(at),
            }
            at += 1;
        }
        Ok(())
    }

    /// Takes in what the folder `at` holds; false once the walk is to end. A
    /// listing that fails partway is left there: it may fail for ever.
    fn read(&mut self, at: usize, folder: &Path, list: impl Iterator<Item = io::Result<DirEntry>>) -> bool {
        for entry in list {
            let Ok(entry) = entry else {
                self.refuse(at);
                break;
            };
            let Ok(kind) = entry.file_type() else { continue };
            if self.end.is_some_and(|end| Instant::now() >= end) {
                self.cut = true;
                return false;
            }
            if plans::closing() || !self.take(folder.join(entry.file_name()), kind) {
                return false;
            }
        }
        true
    }

    fn refuse(&mut self, at: usize) {
        self.folders[at].refused = true;
        self.refused_folders += 1;
    }

    /// Takes one entry in; false when it is a file there is no room for.
    fn take(&mut self, path: PathBuf, kind: FileType) -> bool {
        // std takes a junction for a link too.
        if kind.is_symlink() || self.seen.contains(&path) {
            return true;
        }
        if kind.is_dir() {
            if self.folders.len() >= MOST_FOLDERS {
                self.truncated = true;
                return true;
            }
            self.seen.insert(path.clone());
            self.folders.push(Folder { path, refused: false });
            return true;
        }
        if self.files.len() + self.refused_files >= MOST_FILES {
            self.truncated = true;
            return false;
        }
        self.seen.insert(path.clone());
        // Restart Manager has no answer about any file of a list with one that
        // this account may not open: those are told apart first.
        match win::open_to_ask(&path) {
            Ok(_) => self.files.push(path),
            // Gone since its folder was read.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => self.refused_files += 1,
        }
        true
    }
}

/// `path` as Restart Manager is given it, or None when it is too long for it.
/// With `\\?\` in front where that fits, so a name that ends in a dot is that
/// very name.
fn rm_name(path: &Path) -> Option<Vec<u16>> {
    let fits = |name: &Vec<u16>| name.len() <= LONGEST_NAME + 1;
    let plain = || path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    Some(win::wide_path(path)).filter(fits).or_else(|| Some(plain()).filter(|n| fits(n) && win::shell_can_name(path)))
}

/// What Restart Manager says of one list of files.
#[derive(Default)]
struct Told {
    programs: Vec<RM_PROCESS_INFO>,
    /// How many files the list had.
    files: usize,
    /// Files it does not take.
    odd: Vec<PathBuf>,
    /// Files there was no session left for.
    unknown: usize,
    sessions: usize,
}

impl Told {
    /// Asks about all of `files` at once; when Windows refuses the list, about
    /// each half of it, so one odd file costs the answer about itself only.
    /// The error is Windows's own, and has nothing to do with the files.
    fn ask(&mut self, files: &[(PathBuf, Vec<u16>)]) -> Result<(), u32> {
        if files.is_empty() {
            return Ok(());
        }
        if self.sessions >= MOST_SESSIONS {
            self.unknown += files.len();
            return Ok(());
        }
        self.sessions += 1;
        match programs_using(files.iter().map(|(_, name)| name.as_slice())) {
            Ok(programs) => self.programs.extend(programs),
            Err(Refused::Session(code)) => return Err(code),
            Err(Refused::Files) if files.len() == 1 => self.odd.push(files[0].0.clone()),
            Err(Refused::Files) => {
                let (one, other) = files.split_at(files.len() / 2);
                self.ask(one)?;
                self.ask(other)?;
            }
        }
        Ok(())
    }
}

/// Asks Restart Manager about `files` list by list, telling each answer as it
/// comes, until `stop`. A file nobody uses costs it next to nothing, one in use
/// up to a tenth of a second, and a list cannot be called off: so lists are
/// short, and grow while they are answered at once.
fn ask_in_lists(files: &[(PathBuf, Vec<u16>)], stop: &AtomicBool, tell: &Sender<Result<Told, u32>>) {
    let (mut at, mut size) = (0, SHORT_LIST);
    while at < files.len() && !stop.load(Ordering::Relaxed) && !plans::closing() {
        let list = &files[at..files.len().min(at + size)];
        let began = Instant::now();
        let mut told = Told { files: list.len(), ..Told::default() };
        let answer = told.ask(list).map(|()| told);
        if tell.send(answer).is_err() {
            return;
        }
        at += list.len();
        size = if began.elapsed() < QUICK_LIST { (size * 2).min(LONG_LIST) } else { SHORT_LIST };
    }
}

#[derive(Default)]
struct Answer {
    users: HashMap<u32, User>,
    /// Files Restart Manager does not take: for `ask_holders`.
    odd: Vec<PathBuf>,
    /// Files and folders nothing could be learned about after all.
    unknown_files: usize,
    unknown_folders: usize,
    /// Files there was no time to ask about.
    files_left: usize,
}

impl Answer {
    /// What Restart Manager says of `files` until `end`. The list it is at then
    /// ends on its own thread, for nobody.
    fn ask_manager(&mut self, files: Vec<(PathBuf, Vec<u16>)>, end: Instant) -> Result<(), String> {
        self.files_left = files.len();
        if files.is_empty() {
            return Ok(());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (tell, told) = channel();
        let theirs = stop.clone();
        std::thread::spawn(move || ask_in_lists(&files, &theirs, &tell));
        // Ends when all is told, too: the other end is gone then.
        while let Ok(answer) = told.recv_timeout(end.saturating_duration_since(Instant::now())) {
            let answer = answer.map_err(|code| format!("{NO_ANSWER} (오류 {code})"))?;
            self.files_left -= answer.files;
            self.unknown_files += answer.unknown;
            self.odd.extend(answer.odd);
            for p in answer.programs {
                let pid = p.Process.dwProcessId;
                // Without administrator rights a service comes as RmCritical (one
                // this account may not stop), not RmService: its name tells.
                let service = p.strServiceShortName[0] != 0;
                self.users.entry(pid).or_insert_with(|| user(pid, &text(&p.strAppName), service));
            }
        }
        stop.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// Asks the file system who has the folders open (Restart Manager knows
    /// files only, yet a terminal left in a folder keeps it where it is) and
    /// the odd files: the folders picked, the files, then the other folders,
    /// until `end`. Returns how many folders were asked about. It knows no more
    /// of a program than its process, so what Restart Manager said stays; it
    /// leaves this app out.
    fn ask_holders(&mut self, found: &Found, end: Instant) -> usize {
        let (picked, inner) = found.folders.split_at(found.picked);
        let odd = std::mem::take(&mut self.odd);
        let asked: Vec<(&Path, Option<&Folder>)> = (picked.iter().map(|f| (f.path.as_path(), Some(f))))
            .chain(odd.iter().map(|f| (f.as_path(), None)))
            .chain(inner.iter().map(|f| (f.path.as_path(), Some(f))))
            .collect();
        let paths: Vec<&Path> = asked.iter().map(|(path, _)| *path).collect();
        let answers = holders_of(&paths, end);
        for ((_, folder), pids) in asked.iter().zip(&answers) {
            match (pids, folder) {
                (Some(pids), _) => {
                    for &pid in pids {
                        self.users.entry(pid).or_insert_with(|| user(pid, "", false));
                    }
                }
                (None, None) => self.unknown_files += 1,
                (None, Some(folder)) if !folder.refused => self.unknown_folders += 1,
                _ => {}
            }
        }
        let left = &asked[answers.len()..];
        let folders_left = left.iter().filter(|(_, folder)| folder.is_some()).count();
        self.files_left += left.len() - folders_left;
        found.folders.len() - folders_left
    }
}

/// The holders of the first of `paths`, as many as there is time for until `end`
/// (one a thread at least), in their order. Windows goes through every handle there is
/// for each (about 30 ms), hence the threads.
fn holders_of(paths: &[&Path], end: Instant) -> Vec<Option<Vec<u32>>> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut answers = Vec::new();
        while let Some(at) = Some(next.fetch_add(1, Ordering::Relaxed)).filter(|&at| at < paths.len()) {
            answers.push((at, win::holder_pids(paths[at])));
            if Instant::now() >= end || plans::closing() {
                break;
            }
        }
        answers
    };
    let mut answers: Vec<_> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..HOLDERS_THREADS.min(paths.len())).map(|_| scope.spawn(work)).collect();
        threads.into_iter().flat_map(|t| t.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))).collect()
    });
    // Every path taken was asked about: they are the first ones, without gaps.
    answers.sort_by_key(|(at, _)| *at);
    answers.into_iter().map(|(_, pids)| pids).collect()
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
        // Ample time: other tests run beside this one.
        who_uses_within(&paths, ASK_TIME * 10).unwrap()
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
        let usage = ask(&[&t.path("asked")]);
        assert_eq!((me(&usage), usage.checked), (0, 0));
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

    #[test]
    fn a_terminal_left_in_an_empty_folder_is_named() {
        let t = Temp::new("shell");
        let dir = t.folder("empty");
        let holding = win::tests::Holding::shell(&dir);
        let usage = ask(&[&dir]);
        assert!(usage.users.iter().any(|u| u.pid == holding.pid() && u.name.eq_ignore_ascii_case("cmd.exe")), "{usage:?}");
        assert_eq!((usage.checked, usage.folders, usage.skipped, usage.truncated), (0, 1, 0, false));
    }

    /// As the trash error does (`first_held_folder` in plans.rs).
    #[test]
    fn a_program_with_only_a_folder_inside_open_is_named() {
        let t = Temp::new("watched");
        let held = t.folder(r"top\z\held");
        fs::write(t.path(r"top\a.txt"), "x").unwrap();
        let holding = win::tests::Holding::watcher(&held);
        let usage = ask(&[&t.path("top")]);
        assert!(usage.users.iter().any(|u| u.pid == holding.pid()), "{usage:?}");
    }

    #[test]
    fn a_huge_tree_of_empty_folders_is_not_walked_to_the_end() {
        let t = Temp::new("folders");
        for i in 0..2_100 {
            fs::create_dir(t.path(&format!("{i}"))).unwrap();
        }
        let (_, _file) = t.held("a.txt");
        let began = std::time::Instant::now();
        let usage = who_uses(&[t.0.to_string_lossy().into_owned()]).unwrap();
        eprintln!("2,000 folders: {:?}, {usage:?}", began.elapsed());
        assert!(usage.truncated && usage.folders > 0);
        // The files beside them are still looked at.
        assert_eq!((me(&usage), usage.checked), (1, 1));
    }

    #[test]
    fn a_listing_that_keeps_failing_is_left() {
        let t = Temp::new("failing");
        fs::write(t.path("a.txt"), "x").unwrap();
        let mut found = Found { folders: vec![Folder { path: t.0.clone(), refused: false }], ..Found::default() };
        let list = fs::read_dir(&t.0).unwrap().chain(std::iter::repeat_with(|| Err(io::Error::other("lost"))));
        assert!(found.read(0, &t.0, list));
        assert_eq!((found.files.len(), found.refused_folders, found.folders[0].refused), (1, 1, true));
    }

    #[test]
    fn holders_are_asked_in_order_until_the_time_is_up() {
        let t = Temp::new("time");
        let many = vec![t.0.as_path(); 100];
        let asked = holders_of(&many, Instant::now()).len();
        assert!((1..=HOLDERS_THREADS).contains(&asked), "{asked}");
        assert!(holders_of(&[], Instant::now()).is_empty());
    }

    #[test]
    fn at_the_session_limit_what_was_found_is_kept() {
        let t = Temp::new("limited");
        let (at, _file) = t.held("a.txt");
        let named = [(at.clone(), rm_name(&at).unwrap())];
        let mut told = Told { sessions: MOST_SESSIONS - 1, ..Told::default() };
        assert_eq!(told.ask(&named), Ok(()));
        assert_eq!(told.ask(&named), Ok(()));
        assert_eq!((told.programs.len(), told.unknown), (1, 1));
    }

    /// Hundreds of files in use take Restart Manager longer than there is.
    #[test]
    fn many_files_in_use_are_answered_in_time() {
        let t = Temp::new("busy");
        let _files: Vec<_> = (0..600).map(|i| t.held(&format!("{i}.txt"))).collect();
        let began = Instant::now();
        let usage = who_uses(&[t.0.to_string_lossy().into_owned()]).unwrap();
        eprintln!("600 files in use: {:?}, {usage:?}", began.elapsed());
        assert!(began.elapsed() < ASK_TIME * 2, "{:?}", began.elapsed());
        assert_eq!(me(&usage), 1);
        assert_eq!(usage.cut, usage.checked < 600);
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
