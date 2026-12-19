use std::path::{Path, PathBuf};

use super::{Cmd, Step, Target, UnitError, path_str};

pub const UNIT: &str = "hippocampus.service";
pub const INSTALL_HINT: &str = "the service runs while you are logged in; to keep it running after logout: loginctl enable-linger\n\
     logs: journalctl --user-unit hippocampus.service";
const SYSTEMCTL: &str = "systemctl";

pub fn unit_path(config_dir: &Path) -> PathBuf {
    config_dir.join("systemd/user").join(UNIT)
}

fn quote(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 2);
    out.push('"');
    for c in path.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '%' => out.push_str("%%"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn unit(exe: &Path) -> Result<String, UnitError> {
    let exe = quote(path_str(exe)?);
    Ok(format!(
        "[Unit]\n\
         Description=Hippocampus personal memory service\n\
         \n\
         [Service]\n\
         ExecStart={exe} serve\n\
         Restart=on-failure\n\
         RestartSec=5\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n"
    ))
}

fn ctl(args: &[&str]) -> Cmd {
    Cmd::new(
        SYSTEMCTL,
        std::iter::once("--user").chain(args.iter().copied()),
    )
}

pub fn install(target: &Target) -> Result<Vec<Step>, UnitError> {
    Ok(vec![
        Step::Write {
            path: target.unit_path.clone(),
            bytes: unit(&target.exe)?.into_bytes(),
        },
        Step::Run(ctl(&["daemon-reload"])),
        Step::Run(ctl(&["enable", UNIT])),
        Step::Run(ctl(&["restart", UNIT])),
    ])
}

pub fn uninstall(target: &Target) -> Vec<Step> {
    vec![
        Step::Run(ctl(&["disable", "--now", UNIT]).allow_fail()),
        Step::Remove(target.unit_path.clone()),
        Step::Run(ctl(&["daemon-reload"])),
    ]
}

pub fn status_cmd() -> Cmd {
    ctl(&["is-enabled", UNIT])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::service::Manager;

    fn target() -> Target {
        Target {
            manager: Manager::Systemd,
            exe: "/opt/hippo/hippocampus".into(),
            unit_path: "/home/x/.config/systemd/user/hippocampus.service".into(),
            log: PathBuf::new(),
            uid: None,
            user: None,
        }
    }

    #[test]
    fn unit_snapshot() {
        assert_eq!(
            unit(Path::new("/opt/hippo/hippocampus")).unwrap(),
            "[Unit]\nDescription=Hippocampus personal memory service\n\n[Service]\n\
             ExecStart=\"/opt/hippo/hippocampus\" serve\nRestart=on-failure\nRestartSec=5\n\n\
             [Install]\nWantedBy=default.target\n"
        );
    }

    #[test]
    fn exe_is_quoted_and_escaped() {
        let out = unit(Path::new("/opt/a b/100%/q\"x\\y")).unwrap();
        assert!(out.contains("ExecStart=\"/opt/a b/100%%/q\\\"x\\\\y\" serve\n"));
    }

    #[test]
    fn control_chars_rejected() {
        assert!(matches!(
            unit(Path::new("/a\tb")),
            Err(UnitError::BadPath(_))
        ));
    }

    #[test]
    fn plans_are_exact() {
        let t = target();
        let ctl = |args: &[&str]| Step::Run(ctl(args));
        let steps = install(&t).unwrap();
        assert!(matches!(&steps[0], Step::Write { path, .. } if *path == t.unit_path));
        assert_eq!(
            steps[1..],
            [
                ctl(&["daemon-reload"]),
                ctl(&["enable", UNIT]),
                ctl(&["restart", UNIT])
            ]
        );
        assert_eq!(
            uninstall(&t),
            vec![
                Step::Run(Cmd::new("systemctl", ["--user", "disable", "--now", UNIT]).allow_fail()),
                Step::Remove(t.unit_path.clone()),
                ctl(&["daemon-reload"]),
            ]
        );
        assert_eq!(
            status_cmd(),
            Cmd::new("systemctl", ["--user", "is-enabled", UNIT])
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn unit_passes_systemd_analyze() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(UNIT);
        let exe = std::env::current_exe().unwrap();
        std::fs::write(&file, unit(&exe).unwrap()).unwrap();
        match std::process::Command::new("systemd-analyze")
            .arg("verify")
            .arg(&file)
            .output()
        {
            Ok(out) => {
                assert!(out.status.success());
                assert!(
                    out.stderr.is_empty(),
                    "{}",
                    String::from_utf8_lossy(&out.stderr)
                );
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("skipped: systemd-analyze not found");
            }
            Err(e) => panic!("{e}"),
        }
    }
}
