use std::io::{self, Write};
use std::path::Path;

use crate::domain::AdminPassword;

pub fn write_banner(
    out: &mut impl Write,
    password: &AdminPassword,
    data_dir: &Path,
) -> io::Result<()> {
    writeln!(out, "==== hippocampus admin password (shown once) ====")?;
    writeln!(out, "{}", password.grouped())?;
    writeln!(
        out,
        "store it now; recover with: hippocampus admin reset-password --data-dir {}",
        data_dir.display()
    )?;
    writeln!(out, "=================================================")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banner_carries_password_and_recovery_hint() {
        let password = AdminPassword::generate().unwrap();
        let mut out = Vec::new();
        write_banner(&mut out, &password, Path::new("/data")).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains(&password.grouped()));
        assert!(text.contains("admin reset-password --data-dir /data"));
    }
}
