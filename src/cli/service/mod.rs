use std::ffi::OsString;
use std::io::{self, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use clap::Subcommand;

use super::CliError;
use super::config::ConfigFile;
use super::snippet::endpoint;
use crate::storage::sqlite::create_dir;

pub mod launchd;
pub mod schtasks;
pub mod systemd;

const PROBE_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Manager {
    Launchd,
    Systemd,
    TaskScheduler,
}

impl Manager {
    pub fn current() -> Option<Self> {
        if cfg!(target_os = "macos") {
            Some(Self::Launchd)
        } else if cfg!(target_os = "linux") {
            Some(Self::Systemd)
        } else if cfg!(target_os = "windows") {
            Some(Self::TaskScheduler)
        } else {
            None
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Launchd => "launchd",
            Self::Systemd => "systemd",
            Self::TaskScheduler => "schtasks",
        }
    }

    fn job(self) -> &'static str {
        match self {
            Self::Launchd => launchd::LABEL,
            Self::Systemd => systemd::UNIT,
            Self::TaskScheduler => schtasks::TASK,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub manager: Manager,
    pub exe: PathBuf,
    pub unit_path: PathBuf,
    pub log: PathBuf,
    pub uid: Option<u32>,
    pub user: Option<String>,
}

impl Target {
    pub fn resolve(manager: Manager, runner: &dyn CommandRunner) -> Result<Self, UnitError> {
        let exe = std::env::current_exe().map_err(UnitError::NoExe)?;
        let data = dirs::data_local_dir()
            .ok_or(UnitError::NoDir)?
            .join("hippocampus");
        let mut target = Self {
            manager,
            exe,
            unit_path: PathBuf::new(),
            log: data.join("serve.log"),
            uid: None,
            user: None,
        };
        match manager {
            Manager::Launchd => {
                target.unit_path = launchd::unit_path(&dirs::home_dir().ok_or(UnitError::NoDir)?);
                target.uid = Some(launchd::uid(runner)?);
            }
            Manager::Systemd => {
                target.unit_path = systemd::unit_path(&dirs::config_dir().ok_or(UnitError::NoDir)?);
            }
            Manager::TaskScheduler => {
                target.unit_path = data.join(schtasks::XML_FILE);
                target.user = Some(schtasks::user()?);
            }
        }
        Ok(target)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cmd {
    pub program: &'static str,
    pub args: Vec<OsString>,
    pub allow_fail: bool,
}

impl Cmd {
    pub fn new<S: Into<OsString>>(
        program: &'static str,
        args: impl IntoIterator<Item = S>,
    ) -> Self {
        Self {
            program,
            args: args.into_iter().map(Into::into).collect(),
            allow_fail: false,
        }
    }

    pub fn allow_fail(mut self) -> Self {
        self.allow_fail = true;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    PrivateDir(PathBuf),
    Write { path: PathBuf, bytes: Vec<u8> },
    Remove(PathBuf),
    Run(Cmd),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CmdOutput {
    pub code: Option<i32>,
    pub stdout: String,
}

pub trait CommandRunner {
    fn run(&self, cmd: &Cmd) -> io::Result<CmdOutput>;
}

pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn run(&self, cmd: &Cmd) -> io::Result<CmdOutput> {
        let output = Command::new(cmd.program)
            .args(&cmd.args)
            .stdin(Stdio::null())
            .stderr(Stdio::inherit())
            .output()?;
        Ok(CmdOutput {
            code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum UnitError {
    #[error("service install is not supported on this OS")]
    Unsupported,
    #[error("cannot find the current executable")]
    NoExe(#[source] io::Error),
    #[error("no home or data directory found")]
    NoDir,
    #[error("cannot determine the current user")]
    NoUser,
    #[error("path cannot be written into a service definition: {0}")]
    BadPath(PathBuf),
    #[error("i/o error at {path}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("cannot run {program}")]
    Spawn {
        program: &'static str,
        #[source]
        source: io::Error,
    },
    #[error("installed with Homebrew: use `brew services start hippocampus`")]
    HomebrewManaged,
    #[error("{program} failed with exit code {code:?}")]
    Command {
        program: &'static str,
        code: Option<i32>,
    },
}

pub(crate) fn path_str(path: &Path) -> Result<&str, UnitError> {
    path.to_str()
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or_else(|| UnitError::BadPath(path.to_owned()))
}

pub(crate) fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

fn run_cmd(cmd: &Cmd, runner: &dyn CommandRunner) -> Result<CmdOutput, UnitError> {
    runner.run(cmd).map_err(|source| UnitError::Spawn {
        program: cmd.program,
        source,
    })
}

pub fn execute(steps: &[Step], runner: &dyn CommandRunner) -> Result<(), UnitError> {
    for step in steps {
        match step {
            Step::PrivateDir(dir) => create_dir(dir).map_err(|source| io_err(dir, source))?,
            Step::Write { path, bytes } => {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent).map_err(|source| io_err(parent, source))?;
                }
                std::fs::write(path, bytes).map_err(|source| io_err(path, source))?;
            }
            Step::Remove(path) => match std::fs::remove_file(path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(io_err(path, e)),
                _ => {}
            },
            Step::Run(cmd) => {
                let out = run_cmd(cmd, runner)?;
                if out.code != Some(0) && !cmd.allow_fail {
                    return Err(UnitError::Command {
                        program: cmd.program,
                        code: out.code,
                    });
                }
            }
        }
    }
    Ok(())
}

fn io_err(path: &Path, source: io::Error) -> UnitError {
    UnitError::Io {
        path: path.to_owned(),
        source,
    }
}

pub fn homebrew_managed(exe: &Path) -> bool {
    let resolved = exe.canonicalize().unwrap_or_else(|_| exe.to_owned());
    resolved.components().any(|c| c.as_os_str() == "Cellar")
}

pub fn install_plan(target: &Target) -> Result<Vec<Step>, UnitError> {
    if target.manager != Manager::TaskScheduler && homebrew_managed(&target.exe) {
        return Err(UnitError::HomebrewManaged);
    }
    match target.manager {
        Manager::Launchd => launchd::install(target),
        Manager::Systemd => systemd::install(target),
        Manager::TaskScheduler => schtasks::install(target),
    }
}

pub fn uninstall_plan(target: &Target) -> Result<Vec<Step>, UnitError> {
    match target.manager {
        Manager::Launchd => launchd::uninstall(target),
        Manager::Systemd => Ok(systemd::uninstall(target)),
        Manager::TaskScheduler => Ok(schtasks::uninstall(target)),
    }
}

pub fn status_cmd(target: &Target) -> Result<Cmd, UnitError> {
    match target.manager {
        Manager::Launchd => launchd::status_cmd(target),
        Manager::Systemd => Ok(systemd::status_cmd()),
        Manager::TaskScheduler => Ok(schtasks::status_cmd()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub installed: bool,
    pub listening: bool,
}

pub fn status(
    target: &Target,
    addr: SocketAddr,
    runner: &dyn CommandRunner,
) -> Result<Status, UnitError> {
    let installed = run_cmd(&status_cmd(target)?, runner)?.code == Some(0);
    Ok(Status {
        installed,
        listening: probe(addr),
    })
}

fn probe(addr: SocketAddr) -> bool {
    let ip = match addr.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    TcpStream::connect_timeout(&SocketAddr::new(ip, addr.port()), PROBE_TIMEOUT).is_ok()
}

#[derive(Debug, Subcommand)]
pub enum ServiceCmd {
    /// Install and start the per-user background service.
    Install,
    /// Stop and remove the background service.
    Uninstall,
    /// Show whether the service is installed and listening.
    Status,
}

fn status_lines(target: &Target, addr: SocketAddr, status: Status) -> String {
    let (manager, job) = (target.manager.name(), target.manager.job());
    let installed = if status.installed {
        "installed"
    } else {
        "not installed"
    };
    let listening = if status.listening {
        "listening"
    } else {
        "not listening"
    };
    format!(
        "service   {manager} {job}: {installed}\nendpoint  {}: {listening}\n",
        endpoint(addr)
    )
}

pub fn run(cmd: ServiceCmd) -> Result<(), CliError> {
    let manager = Manager::current().ok_or(UnitError::Unsupported)?;
    let runner = SystemRunner;
    let target = Target::resolve(manager, &runner)?;
    let mut out = io::stdout().lock();
    match cmd {
        ServiceCmd::Install => {
            let config = ConfigFile::default_location()?.load_or_default()?;
            config.check()?;
            execute(&install_plan(&target)?, &runner)?;
            writeln!(out, "installed: {} {}", manager.name(), manager.job())?;
            writeln!(out, "endpoint: {}", endpoint(config.local.addr))?;
            if manager == Manager::Systemd {
                writeln!(out, "{}", systemd::INSTALL_HINT)?;
            }
        }
        ServiceCmd::Uninstall => {
            execute(&uninstall_plan(&target)?, &runner)?;
            writeln!(out, "uninstalled: {} {}", manager.name(), manager.job())?;
        }
        ServiceCmd::Status => {
            let addr = ConfigFile::default_location()?
                .load_or_default()?
                .local
                .addr;
            let status = status(&target, addr, &runner)?;
            write!(out, "{}", status_lines(&target, addr, status))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::net::TcpListener;

    #[derive(Default)]
    struct FakeRunner {
        calls: RefCell<Vec<Cmd>>,
        script: RefCell<VecDeque<CmdOutput>>,
    }

    impl FakeRunner {
        fn scripted(outputs: &[(i32, &str)]) -> Self {
            let script = outputs
                .iter()
                .map(|(code, stdout)| CmdOutput {
                    code: Some(*code),
                    stdout: (*stdout).to_owned(),
                })
                .collect();
            Self {
                script: RefCell::new(script),
                ..Self::default()
            }
        }
    }

    impl CommandRunner for FakeRunner {
        fn run(&self, cmd: &Cmd) -> io::Result<CmdOutput> {
            self.calls.borrow_mut().push(cmd.clone());
            Ok(self.script.borrow_mut().pop_front().unwrap_or(CmdOutput {
                code: Some(0),
                stdout: String::new(),
            }))
        }
    }

    fn run_step(program: &'static str) -> Step {
        Step::Run(Cmd::new(program, ["x"]))
    }

    fn launchd_target() -> Target {
        Target {
            manager: Manager::Launchd,
            exe: "/opt/h".into(),
            unit_path: "/u/a.plist".into(),
            log: "/u/log/serve.log".into(),
            uid: Some(502),
            user: None,
        }
    }

    #[test]
    fn allow_fail_step_continues() {
        let fake = FakeRunner::scripted(&[(3, "")]);
        let steps = [Step::Run(Cmd::new("a", ["x"]).allow_fail()), run_step("b")];
        execute(&steps, &fake).unwrap();
        assert_eq!(fake.calls.borrow().len(), 2);
    }

    #[test]
    fn required_failure_stops_execution() {
        let fake = FakeRunner::scripted(&[(5, "")]);
        let err = execute(&[run_step("a"), run_step("b")], &fake).unwrap_err();
        assert!(matches!(
            err,
            UnitError::Command {
                program: "a",
                code: Some(5)
            }
        ));
        assert_eq!(fake.calls.borrow().len(), 1);
    }

    #[test]
    fn write_creates_parents_and_remove_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b/unit");
        let fake = FakeRunner::default();
        let write = Step::Write {
            path: path.clone(),
            bytes: b"hi".to_vec(),
        };
        execute(&[write, Step::PrivateDir(dir.path().join("p"))], &fake).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"hi");
        execute(&[Step::Remove(path.clone())], &fake).unwrap();
        execute(&[Step::Remove(path)], &fake).unwrap();
        assert!(fake.calls.borrow().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn private_dir_is_0700() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("data");
        execute(&[Step::PrivateDir(sub.clone())], &FakeRunner::default()).unwrap();
        assert_eq!(
            std::fs::metadata(sub).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    #[test]
    fn install_and_uninstall_are_idempotent_end_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let mut t = launchd_target();
        t.unit_path = dir.path().join("LaunchAgents/a.plist");
        t.log = dir.path().join("data/serve.log");
        let fake = FakeRunner::scripted(&[(3, ""), (0, "")]);
        execute(&install_plan(&t).unwrap(), &fake).unwrap();
        execute(&install_plan(&t).unwrap(), &fake).unwrap();
        assert!(t.unit_path.exists());
        execute(&uninstall_plan(&t).unwrap(), &fake).unwrap();
        execute(&uninstall_plan(&t).unwrap(), &fake).unwrap();
        assert!(!t.unit_path.exists());
        let programs: Vec<_> = fake
            .calls
            .borrow()
            .iter()
            .map(|c| c.args[0].clone())
            .collect();
        assert_eq!(programs.len(), 6);
    }

    #[test]
    fn status_reads_exit_code_only() {
        let t = launchd_target();
        let addr: SocketAddr = "127.0.0.1:1".parse().unwrap();
        let on = status(&t, addr, &FakeRunner::scripted(&[(0, "garbage")])).unwrap();
        let off = status(&t, addr, &FakeRunner::scripted(&[(113, "state = running")])).unwrap();
        assert!(on.installed);
        assert!(!off.installed);
    }

    #[test]
    fn listening_true_for_bound_port_and_wildcard() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let t = launchd_target();
        assert!(status(&t, addr, &FakeRunner::default()).unwrap().listening);
        assert!(probe(SocketAddr::from(([0, 0, 0, 0], addr.port()))));
    }

    #[test]
    fn listening_false_for_closed_port() {
        let addr = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let t = launchd_target();
        assert!(!status(&t, addr, &FakeRunner::default()).unwrap().listening);
    }

    #[test]
    fn resolve_parses_uid_from_id_output() {
        let fake = FakeRunner::scripted(&[(0, "502\n")]);
        let t = Target::resolve(Manager::Launchd, &fake).unwrap();
        assert_eq!(t.uid, Some(502));
        assert_eq!(fake.calls.borrow()[0].program, "/usr/bin/id");
        let bad = FakeRunner::scripted(&[(0, "root\n")]);
        assert!(Target::resolve(Manager::Launchd, &bad).is_err());
    }

    #[test]
    fn status_lines_format() {
        let t = launchd_target();
        let s = Status {
            installed: true,
            listening: false,
        };
        assert_eq!(
            status_lines(&t, "127.0.0.1:7473".parse().unwrap(), s),
            "service   launchd dev.hippocampus.serve: installed\n\
             endpoint  http://127.0.0.1:7473/mcp: not listening\n"
        );
    }

    #[test]
    fn homebrew_managed_detects_cellar_paths() {
        for yes in [
            "/opt/homebrew/Cellar/hippocampus/0.1.0/bin/hippocampus",
            "/home/linuxbrew/.linuxbrew/Cellar/hippocampus/0.1.0/bin/hippocampus",
        ] {
            assert!(homebrew_managed(Path::new(yes)), "{yes}");
        }
        for no in ["/usr/bin/hippocampus", "/Users/x/.cargo/bin/hippocampus"] {
            assert!(!homebrew_managed(Path::new(no)), "{no}");
        }
    }

    #[test]
    fn install_refused_for_homebrew_but_uninstall_and_status_work() {
        let mut t = launchd_target();
        t.exe = "/opt/homebrew/Cellar/hippocampus/0.1.0/bin/hippocampus".into();
        let fake = FakeRunner::default();
        let err = install_plan(&t).and_then(|plan| execute(&plan, &fake));
        assert!(matches!(err, Err(UnitError::HomebrewManaged)));
        assert!(fake.calls.borrow().is_empty());
        assert!(uninstall_plan(&t).is_ok());
        assert!(status_cmd(&t).is_ok());
    }
}
