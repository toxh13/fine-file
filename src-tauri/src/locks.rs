//! "사용 중인 프로그램 찾기": which programs have a file, or the files in a
//! folder, open, as Windows's Restart Manager tells it, and which have a folder
//! itself open, as the file system does. It only looks: nothing here ends a program or asks one to close (no RmShutdown, no RmRestart).

use std::collections::{HashMap, HashSet};
use std::fs::{DirEntry, FileType};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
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
    /// Folders the answer is about themselves, the nearest first.
    pub folders: u32,
    /// Files and folders this account may not open: who uses them is not known.
    pub skipped: u32,
    /// Links among the items picked: what they lead to was not looked at.
    pub links: u32,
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
    who_uses_within(paths, ASK_TIME, programs_using)
}

/// A third of `time` each at most for the walk, Restart Manager (`manager`)
/// and the file system's own answers; what one leaves the next has too. One
/// question at a time, its time counted from its turn: files are opened to ask
/// about them, and another question at that moment would name this app.
fn who_uses_within(paths: &[String], time: Duration, manager: impl Manager + Send + 'static) -> Result<Usage, String> {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let began = Instant::now();
    let mut found = Found { end: Some(began + time / 3), ..Found::default() };
    found.walk(paths)?;
    let mut answer = Answer::default();
    let mut named = Vec::new();
    for (at, path) in found.files.iter().enumerate() {
        match rm_name(path) {
            Some(name) => named.push(Named { path: path.clone(), name, picked: at < found.picked_files }),
            None => answer.odd.push(path.clone()),
        }
    }
    answer.ask_manager(named, began + time * 2 / 3, manager);
    answer.ask_holders(&found, began + time);
    let mut users: Vec<User> = answer.users.into_values().collect();
    users.sort_by_cached_key(|u| (u.name.to_lowercase(), u.pid));
    let checked = found.files.len().saturating_sub(answer.unknown_files + answer.files_left);
    // An error only when it left nothing to tell.
    if let Some(code) = answer.failed
        && users.is_empty()
        && checked + answer.folders == 0
    {
        return Err(format!("{NO_ANSWER} (오류 {code})"));
    }
    Ok(Usage {
        users,
        checked: checked as u32,
        folders: answer.folders as u32,
        skipped: (found.refused_files + found.refused_folders + answer.unknown_files + answer.unknown_folders) as u32,
        links: found.links as u32,
        truncated: found.truncated,
        cut: found.cut || answer.files_left + answer.folders_left > 0,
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
    /// How many of `files` and of `folders`, the first ones, were picked themselves.
    picked_files: usize,
    picked: usize,
    refused_files: usize,
    refused_folders: usize,
    /// Links among those picked.
    links: usize,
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
    /// as the app closes; folders there is no room for are left out. The first of
    /// `paths` is looked at however little time there is.
    fn walk(&mut self, paths: &[String]) -> Result<(), String> {
        let mut room = true;
        for (at, path) in paths.iter().map(PathBuf::from).enumerate() {
            if at > 0 && self.late() {
                break;
            }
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
            self.links += usize::from(kind.is_symlink());
            room = self.take(path, kind) && room;
        }
        self.picked_files = self.files.len();
        self.picked = self.folders.len();
        let mut at = 0;
        while room && at < self.folders.len() && !plans::closing() && !self.late() {
            let folder = self.folders[at].path.clone();
            match std::fs::read_dir(win::verbatim(&folder)) {
                Ok(list) => room = self.read(at, &folder, list),
                Err(_) => self.refuse(at),
            }
            at += 1;
        }
        Ok(())
    }

    /// Whether the time for the walk is up, which leaves the answer incomplete.
    /// Asked before each entry: on a slow drive one alone can take long.
    fn late(&mut self) -> bool {
        let late = self.end.is_some_and(|end| Instant::now() >= end);
        self.cut |= late;
        late
    }

    /// Takes in what the folder `at` holds; false once the walk is to end. A
    /// listing that fails partway is left there: it may fail for ever.
    fn read(&mut self, at: usize, folder: &Path, list: impl Iterator<Item = io::Result<DirEntry>>) -> bool {
        for entry in list {
            if self.late() {
                return false;
            }
            let Ok(entry) = entry else {
                self.refuse(at);
                break;
            };
            let Ok(kind) = entry.file_type() else { continue };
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

/// A file as Restart Manager is given it.
struct Named {
    path: PathBuf,
    /// NUL-terminated.
    name: Vec<u16>,
    picked: bool,
}

/// Restart Manager, or what stands in for it in a test.
trait Manager: Fn(&[Named]) -> Result<Vec<RM_PROCESS_INFO>, Refused> {}
impl<F: Fn(&[Named]) -> Result<Vec<RM_PROCESS_INFO>, Refused>> Manager for F {}

/// What Restart Manager says of one list of files.
#[derive(Default)]
struct Told {
    programs: Vec<RM_PROCESS_INFO>,
    /// How many files the list had.
    files: usize,
    /// Files it does not take.
    odd: Vec<PathBuf>,
    /// Files it did not answer about: no session left, or it failed. With
    /// whether they were picked.
    unanswered: Vec<(PathBuf, bool)>,
    sessions: usize,
    /// Windows's error, when it is nothing about the files.
    failed: Option<u32>,
}

impl Told {
    /// Asks about all of `files` at once; when Windows refuses the list, about
    /// each half of it, so one odd file costs the answer about itself only. Once
    /// `stop` is set nobody waits for the answer: no more sessions are begun.
    fn ask(&mut self, files: &[Named], stop: &AtomicBool, manager: &impl Manager) {
        if files.is_empty() {
            return;
        }
        if self.sessions >= MOST_SESSIONS || self.failed.is_some() || stop.load(Ordering::Relaxed) {
            return self.leave(files);
        }
        self.sessions += 1;
        match manager(files) {
            Ok(programs) => self.programs.extend(programs),
            Err(Refused::Session(code)) => {
                self.failed = Some(code);
                self.leave(files);
            }
            Err(Refused::Files) if files.len() == 1 => self.odd.push(files[0].path.clone()),
            Err(Refused::Files) => {
                let (one, other) = files.split_at(files.len() / 2);
                self.ask(one, stop, manager);
                self.ask(other, stop, manager);
            }
        }
    }

    fn leave(&mut self, files: &[Named]) {
        self.unanswered.extend(files.iter().map(|f| (f.path.clone(), f.picked)));
    }
}

/// Asks Restart Manager about `files` list by list, telling each answer as it
/// comes, until `stop` or an error of its own. A file nobody uses costs it next
/// to nothing, one in use up to a tenth of a second, and a list cannot be
/// called off: so lists are short, and grow while they are answered at once.
fn ask_in_lists(files: &[Named], stop: &AtomicBool, tell: &Sender<Told>, manager: &impl Manager) {
    let (mut at, mut size) = (0, SHORT_LIST);
    while at < files.len() && !stop.load(Ordering::Relaxed) && !plans::closing() {
        let list = &files[at..files.len().min(at + size)];
        let began = Instant::now();
        let mut told = Told { files: list.len(), ..Told::default() };
        told.ask(list, stop, manager);
        let failed = told.failed.is_some();
        if tell.send(told).is_err() || failed {
            return;
        }
        at += list.len();
        size = if began.elapsed() < QUICK_LIST { (size * 2).min(LONG_LIST) } else { SHORT_LIST };
    }
}

#[derive(Default)]
struct Answer {
    users: HashMap<u32, User>,
    /// Files Restart Manager does not take, or picked ones it did not answer
    /// about: for `ask_holders`.
    odd: Vec<PathBuf>,
    /// Files and folders nothing could be learned about after all.
    unknown_files: usize,
    unknown_folders: usize,
    /// Files and folders there was no time to ask about.
    files_left: usize,
    folders_left: usize,
    /// Folders answered about themselves.
    folders: usize,
    /// Restart Manager's own error.
    failed: Option<u32>,
}

impl Answer {
    /// What Restart Manager says of `files` until `end`. The list it is at then
    /// ends on its own thread, for nobody. The picked files it leaves out go to
    /// `ask_holders`, before all else that does.
    fn ask_manager(&mut self, files: Vec<Named>, end: Instant, manager: impl Manager + Send + 'static) {
        if files.is_empty() {
            return;
        }
        let files = Arc::new(files);
        let stop = Arc::new(AtomicBool::new(false));
        let (tell, told) = channel();
        let (theirs, their_stop) = (files.clone(), stop.clone());
        std::thread::spawn(move || ask_in_lists(&theirs, &their_stop, &tell, &manager));
        let mut answered = 0;
        let mut picked = Vec::new();
        // Ends when all is told, too: the other end is gone then.
        while let Ok(answer) = told.recv_timeout(end.saturating_duration_since(Instant::now())) {
            answered += answer.files;
            self.failed = self.failed.or(answer.failed);
            self.odd.extend(answer.odd);
            for (path, was_picked) in answer.unanswered {
                if was_picked {
                    picked.push(path);
                } else {
                    self.unknown_files += 1;
                }
            }
            for p in answer.programs {
                let pid = p.Process.dwProcessId;
                // Without administrator rights a service comes as RmCritical (one
                // this account may not stop), not RmService: its name tells.
                let service = p.strServiceShortName[0] != 0;
                self.users.entry(pid).or_insert_with(|| user(pid, &text(&p.strAppName), service));
            }
        }
        stop.store(true, Ordering::Relaxed);
        for file in &files[answered..] {
            if file.picked {
                picked.push(file.path.clone());
            } else if self.failed.is_some() {
                self.unknown_files += 1;
            } else {
                self.files_left += 1;
            }
        }
        picked.append(&mut self.odd);
        self.odd = picked;
    }

    /// Asks the file system who has the folders open (Restart Manager knows
    /// files only, yet a terminal left in a folder keeps it where it is) and
    /// the odd files: the folders picked, the files, then the other folders,
    /// until `end`. It knows no more of a program than its process, so what
    /// Restart Manager said stays.
    fn ask_holders(&mut self, found: &Found, end: Instant) {
        let (picked, inner) = found.folders.split_at(found.picked);
        let odd = std::mem::take(&mut self.odd);
        let asked: Vec<(&Path, Option<&Folder>)> = (picked.iter().map(|f| (f.path.as_path(), Some(f))))
            .chain(odd.iter().map(|f| (f.as_path(), None)))
            .chain(inner.iter().map(|f| (f.path.as_path(), Some(f))))
            .collect();
        let paths: Vec<&Path> = asked.iter().map(|(path, _)| *path).collect();
        let answers = holders_of(&paths, end);
        for ((_, folder), pids) in asked.iter().zip(&answers) {
            self.folders += usize::from(pids.is_some() && folder.is_some());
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
        self.folders_left = left.iter().filter(|(_, folder)| folder.is_some()).count();
        self.files_left += left.len() - self.folders_left;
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

/// The programs using any of `files`.
fn programs_using(files: &[Named]) -> Result<Vec<RM_PROCESS_INFO>, Refused> {
    let names: Vec<*const u16> = files.iter().map(|f| f.name.as_ptr()).collect();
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

    const AMPLE: Duration = Duration::from_secs(120);

    fn named(path: &Path, picked: bool) -> Named {
        Named { path: path.into(), name: rm_name(path).unwrap(), picked }
    }

    /// A Restart Manager that has not answered for as long as the sender lives.
    fn silent() -> (Sender<()>, impl Manager + Send + 'static) {
        let (hold, held) = channel::<()>();
        (hold, move |_: &[Named]| {
            let _ = held.recv();
            Ok(Vec::new())
        })
    }

    fn ask(paths: &[&Path]) -> Usage {
        let paths: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        // Ample time: other tests run beside this one.
        who_uses_within(&paths, AMPLE, programs_using).unwrap()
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

    /// Files are opened for a moment to ask about them: another check at that time would find this app.
    #[test]
    fn checks_wait_for_each_other_and_lose_no_time_by_it() {
        static AT_ONCE: AtomicUsize = AtomicUsize::new(0);
        static MOST: AtomicUsize = AtomicUsize::new(0);
        let t = Temp::new("turns");
        let at = t.path("a.txt");
        fs::write(&at, "x").unwrap();
        let paths = [at.to_string_lossy().into_owned()];
        let slow = |_: &[Named]| {
            MOST.fetch_max(AT_ONCE.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(400));
            AT_ONCE.fetch_sub(1, Ordering::SeqCst);
            Ok(Vec::new())
        };
        std::thread::scope(|s| {
            let asked: Vec<_> = (0..4).map(|_| s.spawn(|| who_uses_within(&paths, Duration::from_millis(1_500), slow))).collect();
            for usage in asked {
                // The last of them waited for longer than its own time.
                assert_eq!(usage.join().unwrap(), Ok(Usage { checked: 1, ..Usage::default() }));
            }
        });
        assert_eq!(MOST.load(Ordering::SeqCst), 1);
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
        assert_eq!(ask(&[&link]), Usage { links: 1, ..Usage::default() });
        assert_eq!(usage.links, 0);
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

    /// Asked of the file system, which says so too when it is this app (a folder,
    /// a name too long for Restart Manager), and does not count the handle that asks.
    #[test]
    fn this_app_is_named_when_it_alone_holds_what_the_file_system_is_asked_about() {
        let t = Temp::new("own");
        let dir = t.folder("dir");
        assert!(ask(&[&dir]).users.is_empty());
        let open = win::open_to_ask(&dir).unwrap();
        let usage = ask(&[&dir]);
        assert_eq!((me(&usage), usage.users.len(), usage.users[0].name.as_str()), (1, 1, THIS_APP));
        drop(open);
        assert!(ask(&[&dir]).users.is_empty());

        let deep = t.folder(&[["d"; 100].concat(), ["e"; 100].concat(), ["f"; 100].concat()].join("\\"));
        let long = deep.join("long.txt");
        let file = File::create(win::verbatim(&long)).unwrap();
        assert_eq!(me(&ask(&[&long])), 1);
        drop(file);
        assert!(ask(&[&long]).users.is_empty());
    }

    #[test]
    fn several_items_with_folders_among_them_are_answered_together() {
        let t = Temp::new("several");
        let (one, _one) = t.held("one.txt");
        let (free, terminal, full) = (t.path("free.txt"), t.folder("terminal"), t.folder("full"));
        fs::write(&free, "x").unwrap();
        let inside = t.path(r"full\inside.txt");
        fs::write(&inside, "x").unwrap();
        let shell = win::tests::Holding::shell(&terminal);
        let watcher = win::tests::Holding::watcher(&inside);
        let link = t.path("link");
        let made = Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&full).output();
        assert!(made.is_ok_and(|o| o.status.success()));

        let usage = ask(&[&one, &terminal, &free, &full, &link]);
        for pid in [std::process::id(), shell.pid(), watcher.pid()] {
            assert_eq!(usage.users.iter().filter(|u| u.pid == pid).count(), 1, "{pid}: {usage:?}");
        }
        assert_eq!((usage.checked, usage.folders, usage.skipped, usage.truncated, usage.cut), (3, 2, 0, false, false));
        // Only the link that was picked itself: one met in a folder is not among what was asked about.
        assert_eq!(usage.links, 1);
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
        let mut found = Found::default();
        found.walk(&[t.0.to_string_lossy().into_owned()]).unwrap();
        // The files beside them are still looked at.
        assert_eq!((found.truncated, found.folders.len(), found.files.len()), (true, MOST_FOLDERS, 1));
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
        let files = [named(&at, true)];
        let mut told = Told { sessions: MOST_SESSIONS - 1, ..Told::default() };
        let go = AtomicBool::new(false);
        told.ask(&files, &go, &programs_using);
        told.ask(&files, &go, &programs_using);
        assert_eq!((told.programs.len(), told.unanswered), (1, vec![(at, true)]));
    }

    /// A list Restart Manager refuses is asked about again in halves, session after session.
    #[test]
    fn a_list_being_halved_ends_when_nobody_waits_for_it() {
        let t = Temp::new("halved");
        let files: Vec<Named> = (0..64).map(|i| named(&t.path(&format!("{i}")), false)).collect();
        let (stop, sessions) = (AtomicBool::new(false), AtomicUsize::new(0));
        let mut told = Told::default();
        told.ask(&files, &stop, &|_: &[Named]| {
            if sessions.fetch_add(1, Ordering::Relaxed) == 2 {
                stop.store(true, Ordering::Relaxed);
            }
            Err(Refused::Files)
        });
        assert_eq!((sessions.into_inner(), told.unanswered.len()), (3, 64));
    }

    #[test]
    fn the_time_is_looked_at_for_every_entry() {
        let t = Temp::new("entries");
        let walked = |paths: &[&Path]| {
            let paths: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
            let mut found = Found { end: Some(Instant::now()), ..Found::default() };
            found.walk(&paths).unwrap();
            (found.files.len(), found.folders.len(), found.cut)
        };
        let (one, _one) = t.held("one.txt");
        let (two, _two) = t.held("two.txt");
        // The first one picked is looked at however late it is.
        assert_eq!(walked(&[&one]), (1, 0, false));
        assert_eq!(walked(&[&one, &two]), (1, 0, true));
        // A folder not read in time is not a complete answer, though there is nothing in it.
        assert_eq!(walked(&[&t.folder("empty")]), (0, 1, true));
        // Entries that cannot be told what they are take time too.
        let mut found = Found { end: Some(Instant::now()), ..Found::default() };
        found.folders.push(Folder { path: t.0.clone(), refused: false });
        assert!(!found.read(0, &t.0, std::iter::once(Err(io::Error::other("slow")))));
        assert_eq!((found.cut, found.refused_folders), (true, 0));
    }

    #[test]
    fn a_folder_there_is_no_time_for_is_cut_short() {
        let t = Temp::new("notime");
        fs::write(t.path("a.txt"), "x").unwrap();
        let usage = who_uses_within(&[t.0.to_string_lossy().into_owned()], Duration::ZERO, programs_using).unwrap();
        assert_eq!((usage.checked, usage.folders, usage.cut), (0, 1, true));
    }

    #[test]
    fn a_picked_file_restart_manager_is_silent_about_is_asked_about_otherwise() {
        let t = Temp::new("silent");
        let at = t.path("a.txt");
        fs::write(&at, "x").unwrap();
        let holding = win::tests::Holding::watcher(&at);
        let (_hold, manager) = silent();
        let usage = who_uses_within(&[at.to_string_lossy().into_owned()], Duration::ZERO, manager).unwrap();
        assert!(usage.users.iter().any(|u| u.pid == holding.pid()), "{usage:?}");
        assert_eq!((usage.checked, usage.skipped, usage.cut), (1, 0, false));
    }

    #[test]
    fn files_in_folders_it_is_silent_about_are_left() {
        let t = Temp::new("left");
        let (at, _file) = t.held("a.txt");
        let (_hold, manager) = silent();
        let mut answer = Answer::default();
        answer.ask_manager(vec![named(&at, false), named(&at, false)], Instant::now(), manager);
        assert_eq!((answer.files_left, answer.unknown_files, answer.odd.len()), (2, 0, 0));
    }

    /// Error 353: the user's 64 sessions are taken.
    #[test]
    fn an_error_later_on_keeps_what_was_found() {
        let t = Temp::new("later");
        let dir = t.folder("in");
        let _files: Vec<_> = (0..10).map(|i| t.held(&format!(r"in\{i}.txt"))).collect();
        let holding = win::tests::Holding::shell(&dir);
        let lists = AtomicUsize::new(0);
        let manager = move |files: &[Named]| match lists.fetch_add(1, Ordering::Relaxed) {
            0 => programs_using(files),
            _ => Err(Refused::Session(353)),
        };
        let usage = who_uses_within(&[dir.to_string_lossy().into_owned()], AMPLE, manager).unwrap();
        assert!(me(&usage) == 1 && usage.users.iter().any(|u| u.pid == holding.pid()), "{usage:?}");
        assert_eq!((usage.checked, usage.skipped, usage.cut), (4, 6, false));
    }

    #[test]
    fn an_error_is_one_only_when_nothing_was_learned() {
        let t = Temp::new("error");
        let (at, file) = t.held("a.txt");
        drop(file);
        let paths = [at.to_string_lossy().into_owned()];
        let usage = who_uses_within(&paths, AMPLE, |_: &[Named]| Err(Refused::Session(353))).unwrap();
        assert_eq!((usage.checked, usage.skipped), (1, 0));
        // Gone meanwhile: the file system has no answer either.
        let gone = move |_: &[Named]| {
            fs::remove_file(&at).unwrap();
            Err(Refused::Session(353))
        };
        assert_eq!(who_uses_within(&paths, AMPLE, gone), Err(format!("{NO_ANSWER} (오류 353)")));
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
        // An elevated CI runner with backup rights opens it all the same.
        let stopped = win::open_to_ask(&denied).is_err();
        let (all, alone) = (ask(&[&t.0]), ask(&[&denied]));
        acl(&["/remove:d", "*S-1-1-0"]);
        if !stopped {
            assert_eq!((me(&all), all.checked, all.skipped), (1, 2, 0));
            return;
        }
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
