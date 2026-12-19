use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encryption {
    On,
    Off,
    Unknown(&'static str),
}

struct Captured {
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    success: bool,
    stdout: String,
}

fn capture(program: &str, args: &[&OsStr]) -> Result<Captured, &'static str> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|_| "cannot run the probe command")?;
    let stdout = String::from_utf8(output.stdout).map_err(|_| "probe output is not text")?;
    Ok(Captured {
        success: output.status.success(),
        stdout,
    })
}

pub fn parse_fdesetup(stdout: &str) -> Encryption {
    match stdout.trim() {
        "true" => Encryption::On,
        "false" => Encryption::Off,
        _ => Encryption::Unknown("unexpected fdesetup output"),
    }
}

pub fn findmnt_source(stdout: &str) -> Result<&str, Encryption> {
    let source = stdout.lines().next().unwrap_or_default().trim();
    if source.starts_with("/dev/") {
        Ok(source)
    } else {
        Err(Encryption::Unknown(
            "data directory is not on a block device",
        ))
    }
}

pub fn parse_lsblk(stdout: &str) -> Encryption {
    let mut lines = stdout.lines().map(str::trim).filter(|l| !l.is_empty());
    match lines.next() {
        None => Encryption::Unknown("lsblk printed nothing"),
        Some(first) if first == "crypt" || lines.any(|l| l == "crypt") => Encryption::On,
        Some(_) => Encryption::Off,
    }
}

pub fn parse_bitlocker(stdout: &str) -> Encryption {
    match stdout.trim() {
        "1" => Encryption::On,
        "2" => Encryption::Off,
        _ => Encryption::Unknown("unexpected BitLocker value"),
    }
}

#[cfg(target_os = "macos")]
fn run_probe(_: &Path) -> Result<Encryption, &'static str> {
    let out = capture("/usr/bin/fdesetup", &[OsStr::new("isactive")])?;
    Ok(parse_fdesetup(&out.stdout))
}

#[cfg(target_os = "linux")]
fn run_probe(dir: &Path) -> Result<Encryption, &'static str> {
    let args = ["-n", "-o", "SOURCE", "-v", "--target"].map(OsStr::new);
    let mount = capture("findmnt", &[&args[..], &[dir.as_os_str()]].concat())?;
    if !mount.success {
        return Ok(Encryption::Unknown("findmnt failed"));
    }
    let source = match findmnt_source(&mount.stdout) {
        Ok(source) => source,
        Err(unknown) => return Ok(unknown),
    };
    let args = ["-n", "-s", "-o", "TYPE"].map(OsStr::new);
    let stack = capture("lsblk", &[&args[..], &[OsStr::new(source)]].concat())?;
    if !stack.success {
        return Ok(Encryption::Unknown("lsblk failed"));
    }
    Ok(parse_lsblk(&stack.stdout))
}

#[cfg(windows)]
fn run_probe(dir: &Path) -> Result<Encryption, &'static str> {
    let text = dir.to_string_lossy();
    let mut chars = text.chars();
    let letter = match (chars.next(), chars.next()) {
        (Some(l), Some(':')) if l.is_ascii_alphabetic() => l,
        _ => return Ok(Encryption::Unknown("data directory has no drive letter")),
    };
    let script = format!(
        "(New-Object -ComObject Shell.Application).NameSpace('{letter}:').Self.ExtendedProperty('System.Volume.BitLockerProtection')"
    );
    let args = ["-NoProfile", "-NonInteractive", "-Command", &script].map(OsStr::new);
    let out = capture("powershell", &args)?;
    Ok(parse_bitlocker(&out.stdout))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn run_probe(_: &Path) -> Result<Encryption, &'static str> {
    Err("unsupported OS")
}

pub fn probe(data_dir: &Path) -> Encryption {
    run_probe(data_dir).unwrap_or_else(Encryption::Unknown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fdesetup_true_false_other() {
        assert_eq!(parse_fdesetup("true\n"), Encryption::On);
        assert_eq!(parse_fdesetup("false\n"), Encryption::Off);
        assert!(matches!(parse_fdesetup("Error: x"), Encryption::Unknown(_)));
        assert!(matches!(parse_fdesetup(""), Encryption::Unknown(_)));
    }

    #[test]
    fn fdesetup_exit_1_is_off_not_unknown() {
        assert_eq!(parse_fdesetup("false\n"), Encryption::Off);
    }

    #[test]
    fn lsblk_crypt_on() {
        assert_eq!(parse_lsblk("lvm\ncrypt\npart\ndisk\n"), Encryption::On);
        assert_eq!(parse_lsblk("crypt\ndisk\n"), Encryption::On);
    }

    #[test]
    fn lsblk_plain_off() {
        assert_eq!(parse_lsblk("part\ndisk\n"), Encryption::Off);
        assert!(matches!(parse_lsblk("\n"), Encryption::Unknown(_)));
    }

    #[test]
    fn findmnt_overlay_unknown() {
        assert!(matches!(
            findmnt_source("overlay\n"),
            Err(Encryption::Unknown(_))
        ));
        assert!(matches!(findmnt_source(""), Err(Encryption::Unknown(_))));
    }

    #[test]
    fn findmnt_strips_nothing_with_v() {
        assert_eq!(
            findmnt_source("/dev/mapper/luks-x\n"),
            Ok("/dev/mapper/luks-x")
        );
    }

    #[test]
    fn bitlocker_1_on_2_off_else_unknown() {
        assert_eq!(parse_bitlocker("1\r\n"), Encryption::On);
        assert_eq!(parse_bitlocker("2\r\n"), Encryption::Off);
        assert!(matches!(parse_bitlocker("0"), Encryption::Unknown(_)));
        assert!(matches!(parse_bitlocker(""), Encryption::Unknown(_)));
    }

    #[test]
    fn real_probe_smoke() {
        let dir = std::env::temp_dir();
        println!("disk encryption probe: {:?}", probe(&dir));
    }
}
