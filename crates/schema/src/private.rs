// SPDX-License-Identifier: Apache-2.0
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::process::Command;

#[derive(Debug, thiserror::Error)]
pub enum Unreadable {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Refused(String),
}

pub fn read_private(path: &Path) -> Result<String, Unreadable> {
    let file = std::fs::File::open(path)?;
    let meta = file.metadata()?;
    let acl = cfg!(target_os = "macos") && listed_acl(&std::fs::canonicalize(path)?, meta.ino())?;
    if meta.permissions().mode() & 0o044 != 0 || acl {
        return Err(Unreadable::Refused(format!(
            "{} is readable by group or others; chmod 600 it and remove any ACL",
            path.display()
        )));
    }
    Ok(std::io::read_to_string(file)?)
}

// std cannot read a macOS ACL, so ls lists it; on Linux an ACL shows in the group bits.
fn listed_acl(path: &Path, ino: u64) -> Result<bool, Unreadable> {
    let out = Command::new("/bin/ls")
        .arg("-ldeiq")
        .arg("--")
        .arg(path)
        .output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || text.split_whitespace().next() != Some(&ino.to_string()) {
        return Err(Unreadable::Refused(format!(
            "{} could not be checked for an ACL",
            path.display()
        )));
    }
    Ok(text.lines().count() > 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_others_can_read_is_refused_and_an_owner_only_one_is_read() {
        let path = std::env::temp_dir().join(format!("schema-private-{}", std::process::id()));
        std::fs::write(&path, "secret\n").unwrap();
        for mode in [0o644, 0o640, 0o604] {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            match read_private(&path) {
                Err(Unreadable::Refused(m)) => {
                    assert!(m.ends_with("chmod 600 it and remove any ACL"));
                }
                other => panic!("mode {mode:o}: {other:?}"),
            }
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(read_private(&path).unwrap(), "secret\n");
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(read_private(&path), Err(Unreadable::Io(_))));
    }
}
