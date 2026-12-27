//! Runs a program with a log file, a time limit and its peak memory.
//!
//! Each program gets its own process group. When its time is over, or when this program gets a signal, the whole
//! group ends: the program and everything that it started. The temporary folders go away too.

use anyhow::{bail, Context, Result};
use flow::mem::peak_of;
use sha2::{Digest as _, Sha256};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, Once};
use std::time::{Duration, Instant};

/// How a program ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    Code(i32),
    Signal(i32),
    TimeOver,
}

impl Exit {
    /// One number for the notes of a scan: the exit code, the negative number of the signal, or 124 as `timeout` gives it.
    pub fn number(self) -> i32 {
        match self {
            Exit::Code(code) => code,
            Exit::Signal(signal) => -signal,
            Exit::TimeOver => 124,
        }
    }
}

impl std::fmt::Display for Exit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Exit::Code(code) => write!(f, "stopped with exit code {code}"),
            Exit::Signal(libc::SIGKILL) => write!(
                f,
                "was killed by the system (the usual reason: the memory of the machine is full)"
            ),
            Exit::Signal(signal) => write!(f, "was stopped by signal {signal}"),
            Exit::TimeOver => write!(f, "reached the time limit"),
        }
    }
}

/// What a program needed.
#[derive(Clone, Copy, Debug)]
pub struct Use {
    pub exit: Exit,
    pub time: Duration,
    /// Peak memory in MB
    pub memory_mb: u64,
}

/// The output of a short program.
#[derive(Clone, Debug)]
pub struct Output {
    pub exit: Exit,
    pub text: String,
    pub errors: String,
}

impl Output {
    pub fn ok(&self) -> bool {
        self.exit == Exit::Code(0)
    }
}

/// Things that must not stay when this program ends early.
struct Running {
    groups: Vec<libc::pid_t>,
    folders: Vec<PathBuf>,
}

static RUNNING: Mutex<Running> = Mutex::new(Running {
    groups: Vec::new(),
    folders: Vec::new(),
});

fn running() -> MutexGuard<'static, Running> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Runs a program to its end. Its output goes to the end of the file `log`.
pub fn run(command: &mut Command, log: &Path, limit: Option<Duration>) -> Result<Use> {
    let out = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .with_context(|| format!("cannot write {}", log.display()))?;
    let errors = out.try_clone().context("cannot open the log twice")?;
    command.stdout(out).stderr(errors);
    let start = Instant::now();
    let group = Group::start(command)?;
    let (status, peak) = group.wait(start, limit)?;
    Ok(Use {
        exit: status,
        time: start.elapsed(),
        memory_mb: peak >> 20,
    })
}

/// Runs a short program and gives what it prints. `folder` is a place for its output.
pub fn output(
    command: &mut Command,
    folder: &TempFolder,
    limit: Option<Duration>,
) -> Result<Output> {
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let file = |what: &str| folder.path().join(format!("{what}-{number}.txt"));
    let (text, errors) = (file("out"), file("err"));
    let create =
        |f: &Path| File::create(f).with_context(|| format!("cannot write {}", f.display()));
    command.stdout(create(&text)?).stderr(create(&errors)?);
    let (exit, _) = Group::start(command)?.wait(Instant::now(), limit)?;
    let read = |f: &Path| -> Result<String> {
        let bytes = fs::read(f).with_context(|| format!("cannot read {}", f.display()))?;
        let _ = fs::remove_file(f);
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    Ok(Output {
        exit,
        text: read(&text)?,
        errors: read(&errors)?,
    })
}

/// The first lines that a program wrote, without the empty ones.
pub fn first_lines(text: &str, most: usize) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut first = lines[..lines.len().min(most)].join("\n");
    if lines.len() > most {
        first += &format!("\n... and {} more lines", lines.len() - most);
    }
    first
}

/// A hash of the content of a file.
pub fn file_digest(file: &Path) -> Result<String> {
    let work = || -> io::Result<String> {
        let mut input = File::open(file)?;
        let mut all = Sha256::new();
        let mut piece = vec![0; 1 << 20];
        loop {
            match input.read(&mut piece)? {
                0 => return Ok(hex::encode(all.finalize())),
                n => all.update(&piece[..n]),
            }
        }
    };
    work().with_context(|| format!("cannot read {}", file.display()))
}

/// The memory that all programs here can use together: of the machine, or of the container.
pub fn memory_of_machine_mb() -> u64 {
    // SAFETY: sysconf only reads a number
    let of = |name| u64::try_from(unsafe { libc::sysconf(name) }).unwrap_or(0);
    let machine = of(libc::_SC_PHYS_PAGES) * of(libc::_SC_PAGESIZE);
    let limit = fs::read_to_string("/sys/fs/cgroup/memory.max").unwrap_or_default();
    // the file says `max` when there is no limit
    let limit = limit.trim().parse().unwrap_or(u64::MAX);
    machine.min(limit) >> 20
}

/// Finds a program the way a shell does: a name without `/` in the folders of PATH.
pub fn find(program: &Path) -> Option<PathBuf> {
    let runs = |f: &Path| {
        fs::metadata(f).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if program.components().count() > 1 || program.is_absolute() {
        return std::path::absolute(program).ok().filter(|f| runs(f));
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter_map(|folder| std::path::absolute(folder.join(program)).ok())
        .find(|f| runs(f))
}

/// Does `work` without an end in the middle: a signal waits until it is done.
pub fn undisturbed<T>(work: impl FnOnce() -> T) -> T {
    let _held = running();
    work()
}

/// A process group with one program and what it starts.
struct Group {
    id: libc::pid_t,
    /// The memory in bytes that the system can count for the program although it belongs to this one.
    /// See [`flow::mem::peak_of`].
    not_its_own: u64,
}

impl Group {
    fn start(command: &mut Command) -> Result<Group> {
        watch_signals()?;
        let name = Path::new(command.get_program()).display().to_string();
        command.stdin(Stdio::null()).process_group(0);
        end_with_parent(command);
        // a signal takes the same lock, so no program can start behind its back
        let mut all = running();
        let child = command
            .spawn()
            .with_context(|| format!("cannot start {name}"))?;
        let id = child.id() as libc::pid_t;
        all.groups.push(id);
        Ok(Group {
            id,
            not_its_own: peak_of(std::process::id()).unwrap_or(0),
        })
    }

    /// Waits until the program ends. Whatever it left behind in its group ends with it.
    /// Also gives the peak memory of the program in bytes.
    fn wait(self, start: Instant, limit: Option<Duration>) -> Result<(Exit, u64)> {
        let mut late = false;
        let mut seen = 0;
        let mut pause = Duration::from_millis(1);
        while !self.has_ended()? {
            if !late && limit.is_some_and(|l| start.elapsed() >= l) {
                late = true;
                self.kill();
            }
            seen = peak_of(self.id as u32).unwrap_or(seen);
            std::thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_millis(50));
        }
        // the ended program holds its number until `collect`, so no signal can hit another group
        let mut all = running();
        self.kill();
        let (status, usage) = self.collect()?;
        all.groups.retain(|g| *g != self.id);
        drop(all);
        let exit = if late {
            Exit::TimeOver
        } else if libc::WIFSIGNALED(status) {
            Exit::Signal(libc::WTERMSIG(status))
        } else {
            Exit::Code(libc::WEXITSTATUS(status))
        };
        let peak = peak_bytes(&usage);
        // a small program: the last look is the best number that there is
        let peak = if peak > self.not_its_own { peak } else { seen };
        Ok((exit, peak))
    }

    /// Asks without taking the result away: the number of the process stays in use.
    fn has_ended(&self) -> Result<bool> {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let how = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
        let r = unsafe { libc::waitid(libc::P_PID, self.id as libc::id_t, &mut info, how) };
        if r == 0 {
            return Ok(unsafe { info.si_pid() } == self.id);
        }
        match io::Error::last_os_error() {
            e if e.kind() == io::ErrorKind::Interrupted => Ok(false),
            e => Err(e).context("cannot wait for a program"),
        }
    }

    fn collect(&self) -> Result<(libc::c_int, libc::rusage)> {
        let mut status = 0;
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        loop {
            let r = unsafe { libc::wait4(self.id, &mut status, 0, &mut usage) };
            if r == self.id {
                return Ok((status, usage));
            }
            let e = io::Error::last_os_error();
            if e.kind() != io::ErrorKind::Interrupted {
                return Err(e).context("cannot wait for a program");
            }
        }
    }

    fn kill(&self) {
        kill_group(self.id);
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        running().groups.retain(|g| *g != self.id);
    }
}

fn kill_group(id: libc::pid_t) {
    unsafe { libc::kill(-id, libc::SIGKILL) };
}

/// Linux ends the program also when this one is killed without a chance to clean up.
#[cfg(target_os = "linux")]
fn end_with_parent(command: &mut Command) {
    let parent = std::process::id() as libc::pid_t;
    let ask = move || {
        if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong) } != 0 {
            return Err(io::Error::last_os_error());
        }
        if unsafe { libc::getppid() } != parent {
            return Err(io::Error::other("the parent has ended"));
        }
        Ok(())
    };
    // prctl and getppid are safe between fork and exec
    unsafe { command.pre_exec(ask) };
}

#[cfg(not(target_os = "linux"))]
fn end_with_parent(_command: &mut Command) {}

fn peak_bytes(usage: &libc::rusage) -> u64 {
    let peak = usage.ru_maxrss as u64;
    // macOS counts bytes, the other systems count KB
    if cfg!(target_os = "macos") {
        peak
    } else {
        peak << 10
    }
}

/// The end of a pipe that the signal handler writes to.
static SIGNAL_PIPE: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_signal(signal: libc::c_int) {
    // only `write` is allowed here: the thread at the other end does the work
    let byte = signal as u8;
    unsafe {
        libc::write(
            SIGNAL_PIPE.load(Ordering::Relaxed),
            (&byte as *const u8).cast(),
            1,
        )
    };
}

/// From the first program on, Ctrl-C and the like first end the programs and remove the temporary folders.
fn watch_signals() -> Result<()> {
    static ONCE: Once = Once::new();
    let mut result = Ok(());
    ONCE.call_once(|| result = start_watch());
    result
}

fn start_watch() -> Result<()> {
    let mut ends = [0; 2];
    if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error()).context("cannot watch for signals");
    }
    for end in ends {
        unsafe { libc::fcntl(end, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    SIGNAL_PIPE.store(ends[1], Ordering::Relaxed);
    std::thread::Builder::new()
        .name("signals".to_string())
        .spawn(move || end_on_signal(ends[0]))
        .context("cannot watch for signals")?;
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        let handler = on_signal as extern "C" fn(libc::c_int);
        unsafe {
            // `nohup` starts a program with an ignored signal: keep that
            if libc::signal(signal, handler as libc::sighandler_t) == libc::SIG_IGN {
                libc::signal(signal, libc::SIG_IGN);
            }
        }
    }
    Ok(())
}

fn end_on_signal(pipe: libc::c_int) {
    let mut byte = 0u8;
    while unsafe { libc::read(pipe, (&mut byte as *mut u8).cast(), 1) } != 1 {}
    // The lock is never given back: no program starts any more, and no thread acts on the end of a killed one.
    let all = running();
    for group in &all.groups {
        kill_group(*group);
    }
    for folder in &all.folders {
        let _ = fs::remove_dir_all(folder);
    }
    unsafe {
        libc::signal(byte as libc::c_int, libc::SIG_DFL);
        libc::raise(byte as libc::c_int);
    }
    std::process::exit(128 + byte as i32);
}

/// Makes a folder of the results. A results folder can come with a repository from somebody else: a symbolic link there
/// must not lead this program to another folder.
pub fn make_folder(path: &Path) -> Result<()> {
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) {
        bail!(
            "{} is a symbolic link, and results are only written to real folders. Remove the link, or give the folder \
             that you want with --results",
            path.display()
        );
    }
    fs::create_dir_all(path).with_context(|| format!("cannot create {}", path.display()))
}

/// Writes a new file. What has this name now goes away, and a symbolic link there is not followed.
pub fn write_new(path: &Path, text: &[u8]) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    File::create_new(path)?.write_all(text)
}

static NEXT: AtomicU64 = AtomicU64::new(0);

/// A folder that is gone when this program ends, also after a signal.
pub struct TempFolder {
    path: PathBuf,
}

impl TempFolder {
    /// A new folder in the folder for temporary files of the system.
    pub fn new() -> Result<TempFolder> {
        let parent = std::env::temp_dir();
        for _ in 0..1000 {
            let number = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("panopticode-{}-{number}", std::process::id()));
            match TempFolder::create(&path) {
                Ok(folder) => return Ok(folder),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(e).with_context(|| format!("cannot create {}", path.display()))
                }
            }
        }
        bail!("cannot create a temporary folder in {}", parent.display())
    }

    /// The folder `path`, empty. What an older run left there goes away.
    pub fn at(path: &Path) -> Result<TempFolder> {
        let create = || {
            match fs::remove_dir_all(path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
            TempFolder::create(path)
        };
        create().with_context(|| format!("cannot create {}", path.display()))
    }

    fn create(path: &Path) -> io::Result<TempFolder> {
        let mut all = running();
        fs::DirBuilder::new().mode(0o700).create(path)?;
        all.folders.push(path.to_path_buf());
        Ok(TempFolder {
            path: path.to_path_buf(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
        running().folders.retain(|f| f != &self.path);
    }
}

/// `program` with these arguments. When it uses `git`, the settings of the repository start no program: the repository
/// can come from somebody else.
pub fn command<A: AsRef<OsStr>>(program: &Path, args: impl IntoIterator<Item = A>) -> Command {
    let mut c = Command::new(program);
    c.args(args);
    // the environment can have such settings already
    let count = std::env::var("GIT_CONFIG_COUNT").ok();
    let first: usize = count.and_then(|n| n.parse().ok()).unwrap_or(0);
    for (i, (name, value)) in GIT_SETTINGS.iter().enumerate() {
        c.env(format!("GIT_CONFIG_KEY_{}", first + i), name);
        c.env(format!("GIT_CONFIG_VALUE_{}", first + i), value);
    }
    let count = first + GIT_SETTINGS.len();
    c.env("GIT_CONFIG_COUNT", count.to_string());
    c
}

/// No file monitor and no hook.
pub const GIT_SETTINGS: [(&str, &str); 2] =
    [("core.fsmonitor", "false"), ("core.hooksPath", "/dev/null")];

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        command(Path::new("/bin/sh"), ["-c", script])
    }

    fn alive(process: libc::pid_t) -> bool {
        unsafe { libc::kill(process, 0) == 0 }
    }

    #[test]
    fn gives_the_exit_code_and_the_log() {
        let folder = TempFolder::new().unwrap();
        let log = folder.path().join("log.txt");
        let done = run(&mut shell("echo one; echo two >&2; exit 7"), &log, None).unwrap();
        assert_eq!(done.exit, Exit::Code(7));
        assert!(done.memory_mb < 1000);
        assert_eq!(fs::read_to_string(&log).unwrap(), "one\ntwo\n");
        let done = run(&mut shell("kill -TERM $$"), &log, None).unwrap();
        assert_eq!(done.exit, Exit::Signal(libc::SIGTERM));
        assert_eq!(done.exit.number(), -libc::SIGTERM);
    }

    #[test]
    fn the_memory_of_this_program_does_not_count() {
        let folder = TempFolder::new().unwrap();
        let log = folder.path().join("log.txt");
        let mine = vec![1u8; 300 << 20];
        let done = run(&mut shell("sleep 0.3"), &log, None).unwrap();
        assert!(done.memory_mb < 100, "{} MB", done.memory_mb);
        assert_eq!(std::hint::black_box(&mine).len(), 300 << 20);
    }

    #[test]
    fn the_time_limit_ends_the_children_too() {
        let folder = TempFolder::new().unwrap();
        let log = folder.path().join("log.txt");
        let limit = Some(Duration::from_millis(300));
        let start = Instant::now();
        let done = run(&mut shell("sleep 60 & echo $!; sleep 60"), &log, limit).unwrap();
        assert_eq!(done.exit, Exit::TimeOver);
        assert!(start.elapsed() < Duration::from_secs(20));
        let child: libc::pid_t = fs::read_to_string(&log).unwrap().trim().parse().unwrap();
        assert!(gone(child));
    }

    #[test]
    fn a_child_does_not_outlive_its_parent() {
        let folder = TempFolder::new().unwrap();
        let log = folder.path().join("log.txt");
        run(&mut shell("sleep 60 & echo $!"), &log, None).unwrap();
        let child: libc::pid_t = fs::read_to_string(&log).unwrap().trim().parse().unwrap();
        assert!(gone(child));
    }

    /// The system needs a moment to remove a killed process.
    fn gone(process: libc::pid_t) -> bool {
        (0..200).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            !alive(process)
        })
    }

    #[test]
    fn output_keeps_the_two_streams_apart() {
        let folder = TempFolder::new().unwrap();
        let mut program = shell("echo text; echo trouble >&2; exit 1");
        let o = output(&mut program, &folder, None).unwrap();
        assert!(!o.ok());
        assert_eq!(
            (o.text.as_str(), o.errors.as_str()),
            ("text\n", "trouble\n")
        );
    }

    #[test]
    fn finds_programs_on_the_path_only_by_name() {
        assert!(find(Path::new("sh")).is_some_and(|f| f.is_absolute()));
        assert!(find(Path::new("/bin/sh")).is_some());
        assert!(find(Path::new("no-such-program-here")).is_none());
        assert!(find(Path::new("/bin")).is_none());
    }

    #[test]
    fn a_temporary_folder_goes_away() {
        let folder = TempFolder::new().unwrap();
        let path = folder.path().to_path_buf();
        fs::write(path.join("file"), "x").unwrap();
        assert!(path.is_dir());
        drop(folder);
        assert!(!path.exists());
    }
}
