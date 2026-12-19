use std::path::{Path, PathBuf};

use super::{Cmd, CommandRunner, Step, Target, UnitError, path_str, xml_escape};

pub const LABEL: &str = "dev.hippocampus.serve";
const LAUNCHCTL: &str = "launchctl";
const ID: &str = "/usr/bin/id";

pub fn unit_path(home: &Path) -> PathBuf {
    home.join("Library/LaunchAgents")
        .join(format!("{LABEL}.plist"))
}

pub fn uid(runner: &dyn CommandRunner) -> Result<u32, UnitError> {
    let cmd = Cmd::new(ID, ["-u"]);
    let out = runner.run(&cmd).map_err(|source| UnitError::Spawn {
        program: ID,
        source,
    })?;
    if out.code != Some(0) {
        return Err(UnitError::Command {
            program: ID,
            code: out.code,
        });
    }
    out.stdout.trim().parse().map_err(|_| UnitError::NoUser)
}

pub fn plist(exe: &Path, log: &Path) -> Result<String, UnitError> {
    let exe = xml_escape(path_str(exe)?);
    let log = xml_escape(path_str(log)?);
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{exe}</string>
    <string>serve</string>
  </array>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>StandardErrorPath</key>
  <string>{log}</string>
</dict>
</plist>
"#
    ))
}

fn domain(target: &Target) -> Result<String, UnitError> {
    target
        .uid
        .map(|uid| format!("gui/{uid}"))
        .ok_or(UnitError::NoUser)
}

fn bootout(target: &Target) -> Result<Cmd, UnitError> {
    let service = format!("{}/{LABEL}", domain(target)?);
    Ok(Cmd::new(LAUNCHCTL, ["bootout".to_owned(), service]).allow_fail())
}

pub fn install(target: &Target) -> Result<Vec<Step>, UnitError> {
    let bytes = plist(&target.exe, &target.log)?.into_bytes();
    let log_dir = target.log.parent().ok_or(UnitError::NoDir)?;
    let bootstrap = Cmd::new(
        LAUNCHCTL,
        [
            "bootstrap".into(),
            domain(target)?.into(),
            target.unit_path.clone().into_os_string(),
        ],
    );
    Ok(vec![
        Step::PrivateDir(log_dir.to_owned()),
        Step::Write {
            path: target.unit_path.clone(),
            bytes,
        },
        Step::Run(bootout(target)?),
        Step::Run(bootstrap),
    ])
}

pub fn uninstall(target: &Target) -> Result<Vec<Step>, UnitError> {
    Ok(vec![
        Step::Run(bootout(target)?),
        Step::Remove(target.unit_path.clone()),
    ])
}

pub fn status_cmd(target: &Target) -> Result<Cmd, UnitError> {
    let service = format!("{}/{LABEL}", domain(target)?);
    Ok(Cmd::new(LAUNCHCTL, ["print".to_owned(), service]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::service::Manager;

    fn target() -> Target {
        Target {
            manager: Manager::Launchd,
            exe: "/opt/hippo/bin/hippocampus".into(),
            unit_path: "/home/x/Library/LaunchAgents/dev.hippocampus.serve.plist".into(),
            log: "/home/x/data/hippocampus/serve.log".into(),
            uid: Some(502),
            user: None,
        }
    }

    #[test]
    fn plist_snapshot() {
        let out = plist(
            Path::new("/opt/hippo/bin/hippocampus"),
            Path::new("/d/serve.log"),
        )
        .unwrap();
        assert!(
            out.contains("<string>/opt/hippo/bin/hippocampus</string>\n    <string>serve</string>")
        );
        assert!(out.contains("<key>SuccessfulExit</key>\n    <false/>"));
        assert!(out.contains("<key>StandardErrorPath</key>\n  <string>/d/serve.log</string>"));
        assert!(out.contains("<string>dev.hippocampus.serve</string>"));
        assert!(!out.to_lowercase().contains("token"));
    }

    #[test]
    fn plist_escapes_xml() {
        let out = plist(Path::new("/a&b/<c>\"d'/hippo"), Path::new("/l")).unwrap();
        assert!(out.contains("/a&amp;b/&lt;c&gt;&quot;d&apos;/hippo"));
    }

    #[test]
    fn plist_rejects_control_chars() {
        let err = plist(Path::new("/a\nb"), Path::new("/l")).unwrap_err();
        assert!(matches!(err, UnitError::BadPath(_)));
    }

    #[test]
    fn install_plan_is_exact() {
        let t = target();
        let steps = install(&t).unwrap();
        assert_eq!(steps.len(), 4);
        assert_eq!(
            steps[0],
            Step::PrivateDir("/home/x/data/hippocampus".into())
        );
        assert!(matches!(&steps[1], Step::Write { path, .. } if *path == t.unit_path));
        assert_eq!(
            steps[2],
            Step::Run(
                Cmd::new("launchctl", ["bootout", "gui/502/dev.hippocampus.serve"]).allow_fail()
            )
        );
        assert_eq!(
            steps[3],
            Step::Run(Cmd::new(
                "launchctl",
                ["bootstrap", "gui/502", t.unit_path.to_str().unwrap()]
            ))
        );
    }

    #[test]
    fn uninstall_and_status_plans() {
        let t = target();
        assert_eq!(
            uninstall(&t).unwrap(),
            vec![
                Step::Run(
                    Cmd::new("launchctl", ["bootout", "gui/502/dev.hippocampus.serve"])
                        .allow_fail()
                ),
                Step::Remove(t.unit_path.clone()),
            ]
        );
        assert_eq!(
            status_cmd(&t).unwrap(),
            Cmd::new("launchctl", ["print", "gui/502/dev.hippocampus.serve"])
        );
    }

    #[test]
    fn missing_uid_is_an_error() {
        let mut t = target();
        t.uid = None;
        assert!(matches!(install(&t), Err(UnitError::NoUser)));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn plist_passes_plutil_lint() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.plist");
        let exe = Path::new("/opt/a b/&hippo");
        std::fs::write(&file, plist(exe, Path::new("/tmp/serve.log")).unwrap()).unwrap();
        let status = std::process::Command::new("/usr/bin/plutil")
            .arg("-lint")
            .arg(&file)
            .status()
            .unwrap();
        assert!(status.success());
    }
}
