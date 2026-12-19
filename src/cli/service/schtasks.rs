use super::{Cmd, Step, Target, UnitError, path_str, xml_escape};

pub const TASK: &str = "hippocampus";
pub const XML_FILE: &str = "hippocampus-task.xml";
const SCHTASKS: &str = "schtasks";

pub fn user() -> Result<String, UnitError> {
    user_from(
        std::env::var("USERDOMAIN").ok(),
        std::env::var("USERNAME").ok(),
    )
}

pub(crate) fn user_from(domain: Option<String>, name: Option<String>) -> Result<String, UnitError> {
    match (domain, name) {
        (Some(d), Some(n)) if !d.is_empty() && !n.is_empty() => Ok(format!("{d}\\{n}")),
        _ => Err(UnitError::NoUser),
    }
}

pub fn task_xml(exe: &std::path::Path, user: &str) -> Result<String, UnitError> {
    let exe = xml_escape(path_str(exe)?);
    let user = xml_escape(user);
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Hippocampus personal memory service</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal>
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>255</Count>
    </RestartOnFailure>
    <Enabled>true</Enabled>
  </Settings>
  <Actions>
    <Exec>
      <Command>{exe}</Command>
      <Arguments>serve</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    ))
}

pub fn encode_utf16(xml: &str) -> Vec<u8> {
    std::iter::once(0xFEFF)
        .chain(xml.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn schtasks(args: &[&str]) -> Cmd {
    Cmd::new(SCHTASKS, args.iter().copied())
}

fn end() -> Cmd {
    schtasks(&["/End", "/TN", TASK]).allow_fail()
}

pub fn install(target: &Target) -> Result<Vec<Step>, UnitError> {
    let user = target.user.as_deref().ok_or(UnitError::NoUser)?;
    let create = Cmd::new(
        SCHTASKS,
        [
            "/Create".into(),
            "/TN".into(),
            TASK.into(),
            "/XML".into(),
            target.unit_path.clone().into_os_string(),
            "/F".into(),
        ],
    );
    Ok(vec![
        Step::Write {
            path: target.unit_path.clone(),
            bytes: encode_utf16(&task_xml(&target.exe, user)?),
        },
        Step::Run(end()),
        Step::Run(create),
        Step::Run(schtasks(&["/Run", "/TN", TASK])),
    ])
}

pub fn uninstall(target: &Target) -> Vec<Step> {
    vec![
        Step::Run(end()),
        Step::Run(schtasks(&["/Delete", "/TN", TASK, "/F"])),
        Step::Remove(target.unit_path.clone()),
    ]
}

pub fn status_cmd() -> Cmd {
    schtasks(&["/Query", "/TN", TASK])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::service::Manager;
    use std::path::{Path, PathBuf};

    fn target() -> Target {
        Target {
            manager: Manager::TaskScheduler,
            exe: PathBuf::from(r"C:\Program Files\h\hippocampus.exe"),
            unit_path: PathBuf::from(r"C:\d\hippocampus-task.xml"),
            log: PathBuf::new(),
            uid: None,
            user: Some(r"PC\kai".into()),
        }
    }

    #[test]
    fn xml_has_required_settings() {
        let xml = task_xml(Path::new(r"C:\Program Files\h\hippocampus.exe"), r"PC\kai").unwrap();
        for needle in [
            "<LogonTrigger>",
            r"<UserId>PC\kai</UserId>",
            "<LogonType>InteractiveToken</LogonType>",
            "<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>",
            "<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>",
            "<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>",
            "<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>",
            "<Interval>PT1M</Interval>",
            "<Count>255</Count>",
            r"<Command>C:\Program Files\h\hippocampus.exe</Command>",
            "<Arguments>serve</Arguments>",
        ] {
            assert!(xml.contains(needle), "missing {needle}");
        }
    }

    #[test]
    fn xml_escapes_exe_and_user() {
        let xml = task_xml(Path::new("C:\\a&b\\<h>.exe"), "D\\u&v").unwrap();
        assert!(xml.contains("C:\\a&amp;b\\&lt;h&gt;.exe"));
        assert!(xml.contains("D\\u&amp;v"));
    }

    #[test]
    fn utf16_has_bom_and_round_trips() {
        let xml = task_xml(Path::new(r"C:\h.exe"), r"PC\kai").unwrap();
        let bytes = encode_utf16(&xml);
        assert_eq!(bytes[..2], [0xFF, 0xFE]);
        let units: Vec<u16> = bytes[2..]
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(String::from_utf16(&units).unwrap(), xml);
    }

    #[test]
    fn plans_are_exact() {
        let t = target();
        let steps = install(&t).unwrap();
        assert!(matches!(&steps[0], Step::Write { path, .. } if *path == t.unit_path));
        assert_eq!(
            steps[1..],
            [
                Step::Run(Cmd::new("schtasks", ["/End", "/TN", "hippocampus"]).allow_fail()),
                Step::Run(Cmd::new(
                    "schtasks",
                    [
                        "/Create",
                        "/TN",
                        "hippocampus",
                        "/XML",
                        r"C:\d\hippocampus-task.xml",
                        "/F"
                    ]
                )),
                Step::Run(Cmd::new("schtasks", ["/Run", "/TN", "hippocampus"])),
            ]
        );
        assert_eq!(
            uninstall(&t),
            vec![
                Step::Run(Cmd::new("schtasks", ["/End", "/TN", "hippocampus"]).allow_fail()),
                Step::Run(Cmd::new(
                    "schtasks",
                    ["/Delete", "/TN", "hippocampus", "/F"]
                )),
                Step::Remove(t.unit_path.clone()),
            ]
        );
        assert_eq!(
            status_cmd(),
            Cmd::new("schtasks", ["/Query", "/TN", "hippocampus"])
        );
    }

    #[test]
    fn user_needs_domain_and_name() {
        assert_eq!(
            user_from(Some("PC".into()), Some("kai".into())).unwrap(),
            r"PC\kai"
        );
        assert!(user_from(None, Some("kai".into())).is_err());
        assert!(user_from(Some("PC".into()), None).is_err());
    }
}
