//! "Diesen Rechner freigeben": the app installs the host it carries (in its
//! AppImage) as a system service, and removes it again.
//!
//! The host has to run as root and from boot on, so it cannot run out of
//! the AppImage, which is mounted for one user only. Installing unpacks the
//! AppImage to `/opt/fernsicht/app` and sets up `fernsicht-host-agent.service`
//! (the unit from `packaging/`, pointed at the unpacked host and web
//! viewer); the service then runs on its own. Both steps need root: they
//! run through `pkexec`, which asks for the admin password.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::Context;
use fernsicht_client::{Failure, FailureCode};
use serde::Serialize;

pub const SERVICE: &str = "fernsicht-host-agent.service";
pub const UNIT_PATH: &str = "/etc/systemd/system/fernsicht-host-agent.service";
/// What the service was called before it took the program's name: an
/// install or update removes it.
pub const OLD_SERVICE: &str = "fernsicht-host.service";
pub const OLD_UNIT_PATH: &str = "/etc/systemd/system/fernsicht-host.service";
/// The unit of the host installed as a .deb or .rpm (packaging/nfpm.yaml);
/// one in /etc, the app's, takes precedence as it does for systemd.
pub const PACKAGED_UNIT_PATH: &str = "/usr/lib/systemd/system/fernsicht-host-agent.service";
pub const INSTALL_DIR: &str = "/opt/fernsicht";

/// The unit `packaging/install-host.sh` installs, the one source of it.
const UNIT: &str = include_str!("../../../packaging/fernsicht-host-agent.service");

/// The host service on this computer, as the app shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[derive(ts_rs::TS)]
pub struct HostService {
    /// The service is set up.
    pub installed: bool,
    /// It runs.
    pub active: bool,
    /// Version of the installed host.
    pub version: Option<String>,
    /// Version of the host this app carries; `None` outside an AppImage.
    pub bundled: Option<String>,
    /// This app can install (it runs from an AppImage).
    pub can_install: bool,
}

/// The unit for a host unpacked to `INSTALL_DIR/app`.
pub fn unit() -> String {
    let host = format!("{INSTALL_DIR}/app/usr/bin/fernsicht-host-agent");
    let viewer = format!("{INSTALL_DIR}/app/usr/lib/Fernsicht/viewer");
    UNIT.lines()
        .map(|l| {
            if l.starts_with("ExecStart=") {
                format!("ExecStart={host} --capture kms --encoder auto --input --web-root {viewer}")
            } else {
                l.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

/// Run as root: `$1` the AppImage, `$2` the unit's text, `$3` where the
/// AppImage's file system starts (0: unknown). The AppImage is copied
/// first (a root-owned copy cannot change under us) and unpacked without
/// running it: with `unsquashfs`, else by mounting its file system (the
/// AppImage runtime only as a last resort). The tree belongs to root and
/// is writable by no one else.
pub const INSTALL_SCRIPT: &str = r#"set -eu
appimage=$1
unit=$2
offset=$3
dir=/opt/fernsicht
new=$(mktemp -d /opt/.fernsicht-new.XXXXXX)
mnt=$(mktemp -d /opt/.fernsicht-mnt.XXXXXX)
# Whatever goes wrong: nothing of it stays. Once moved, $new is not there.
clean() {
    umount "$mnt" 2>/dev/null || true
    rmdir "$mnt" 2>/dev/null || true
    rm -rf "$new"
}
trap clean EXIT
cp "$appimage" "$new/Fernsicht.AppImage"
chmod 755 "$new/Fernsicht.AppImage"
# An unsquashfs that cannot (without zstd, say): the next way.
if [ "$offset" != 0 ] && command -v unsquashfs >/dev/null 2>&1 &&
    unsquashfs -no-progress -o "$offset" -d "$new/app" "$new/Fernsicht.AppImage" >/dev/null 2>&1; then
    :
elif rm -rf "$new/app"; [ "$offset" != 0 ] && mount -t squashfs -o loop,ro,nodev,nosuid,offset="$offset" \
        "$new/Fernsicht.AppImage" "$mnt" 2>/dev/null; then
    mkdir "$new/app"
    cp -a "$mnt/." "$new/app/"
    umount "$mnt"
else
    (cd "$new" && ./Fernsicht.AppImage --appimage-extract >/dev/null)
    mv "$new/squashfs-root" "$new/app"
fi
rmdir "$mnt"
rm -f "$new/Fernsicht.AppImage"
chown -R root:root "$new/app"
chmod -R u+rwX,go-w,go+rX "$new/app"
chmod 755 "$new"
systemctl stop fernsicht-host-agent.service 2>/dev/null || true
# The service's old name (before 0.2): gone, the new one replaces it.
systemctl disable --now fernsicht-host.service 2>/dev/null || true
rm -f /etc/systemd/system/fernsicht-host.service
rm -rf "$dir"
mv "$new" "$dir"
if command -v restorecon >/dev/null 2>&1; then restorecon -R "$dir" || true; fi
printf '%s' "$unit" >/etc/systemd/system/fernsicht-host-agent.service
chmod 644 /etc/systemd/system/fernsicht-host-agent.service
systemctl daemon-reload
systemctl enable fernsicht-host-agent.service
systemctl restart fernsicht-host-agent.service
if command -v firewall-cmd >/dev/null 2>&1 && firewall-cmd --state >/dev/null 2>&1; then
    changed=0
    for proto in udp tcp; do
        if ! firewall-cmd --query-port="47800/$proto" >/dev/null 2>&1; then
            firewall-cmd --permanent --add-port="47800/$proto" >/dev/null
            changed=1
        fi
    done
    if [ "$changed" = 1 ]; then firewall-cmd --reload >/dev/null; fi
fi
"#;

/// Run as root: the service and the host go; keys and pairings stay in
/// /var/lib/fernsicht. One unit per call: with one that does not exist,
/// `disable --now` stops none of them (systemd 253 to 256).
pub const UNINSTALL_SCRIPT: &str = r#"set -eu
for unit in fernsicht-host-agent.service fernsicht-host.service; do
    systemctl disable --now "$unit" 2>/dev/null || true
    systemctl stop "$unit" 2>/dev/null || true
    if systemctl is-active --quiet "$unit"; then
        echo "$unit is still running" >&2
        exit 1
    fi
    rm -f "/etc/systemd/system/$unit"
done
rm -rf /opt/fernsicht /usr/local/bin/fernsicht-host-agent /usr/local/share/fernsicht
systemctl daemon-reload
"#;

/// Where an AppImage's file system starts: right after its ELF runtime
/// (the end of the section headers), from the 64-bit little-endian ELF
/// header in `head`.
pub fn elf_end(head: &[u8]) -> Option<u64> {
    if head.len() < 64 || &head[..4] != b"\x7fELF" || head[4] != 2 || head[5] != 1 {
        return None;
    }
    let u16_at = |at: usize| u64::from(u16::from_le_bytes([head[at], head[at + 1]]));
    let sh_offset = u64::from_le_bytes(head[0x28..0x30].try_into().ok()?);
    sh_offset.checked_add(u16_at(0x3a).checked_mul(u16_at(0x3c))?)
}

/// The offset of the AppImage's squashfs, if it is where the ELF header
/// says (`hsqs` there).
fn squashfs_offset(appimage: &Path) -> Option<u64> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(appimage).ok()?;
    let mut head = [0u8; 64];
    f.read_exact(&mut head).ok()?;
    let offset = elf_end(&head)?;
    let mut magic = [0u8; 4];
    f.seek(SeekFrom::Start(offset)).ok()?;
    f.read_exact(&mut magic).ok()?;
    (&magic == b"hsqs").then_some(offset)
}

/// "fernsicht-host-agent 0.1.0" → "0.1.0".
pub fn parse_version(out: &str) -> Option<String> {
    let v = out.split_whitespace().nth(1)?;
    v.chars()
        .next()
        .is_some_and(|c| c.is_ascii_digit())
        .then(|| v.to_owned())
}

/// The host program a unit starts (its `ExecStart`).
pub fn exec_start(unit: &str) -> Option<PathBuf> {
    unit.lines()
        .find_map(|l| l.strip_prefix("ExecStart="))
        .and_then(|cmd| cmd.split_whitespace().next())
        .map(PathBuf::from)
}

fn version_of(program: &Path) -> Option<String> {
    // Asked every few seconds by the UI, and versions rarely change: run
    // the program again only when its file changed.
    type Known = std::collections::HashMap<PathBuf, (std::time::SystemTime, Option<String>)>;
    static KNOWN: std::sync::OnceLock<std::sync::Mutex<Known>> = std::sync::OnceLock::new();
    let modified = std::fs::metadata(program).and_then(|m| m.modified()).ok()?;
    let mut known = KNOWN
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some((at, version)) = known.get(program)
        && *at == modified
    {
        return version.clone();
    }
    let out = Command::new(program).arg("--version").output().ok()?;
    let version = parse_version(&String::from_utf8_lossy(&out.stdout));
    known.insert(program.to_path_buf(), (modified, version.clone()));
    version
}

/// The AppImage this app runs from, and the host next to the app in it.
fn bundle() -> Option<(PathBuf, PathBuf)> {
    let appimage = PathBuf::from(std::env::var_os("APPIMAGE")?);
    let host = std::env::current_exe()
        .ok()?
        .with_file_name("fernsicht-host-agent");
    (appimage.is_file() && host.is_file()).then_some((appimage, host))
}

/// The unit the service runs from: the first one there, in systemd's order
/// (/etc before the package's /usr/lib).
fn installed_unit(read: impl Fn(&str) -> Option<String>) -> Option<String> {
    [UNIT_PATH, OLD_UNIT_PATH, PACKAGED_UNIT_PATH]
        .into_iter()
        .find_map(read)
}

/// What is installed here, and what this app could install.
pub fn status() -> HostService {
    // Under its old name until the next update renames it.
    let unit = installed_unit(|path| std::fs::read_to_string(path).ok());
    let active = [SERVICE, OLD_SERVICE].iter().any(|service| {
        Command::new("systemctl")
            .args(["is-active", "--quiet", service])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    });
    let bundle = bundle();
    HostService {
        installed: unit.is_some(),
        active,
        version: unit
            .as_deref()
            .and_then(exec_start)
            .and_then(|p| version_of(&p)),
        bundled: bundle.as_ref().and_then(|(_, host)| version_of(host)),
        can_install: bundle.is_some(),
    }
}

/// Runs `script` as root through pkexec (the desktop asks for the admin
/// password).
fn as_root(script: &str, args: &[&str]) -> anyhow::Result<()> {
    // By its path: a PATH the user's session set must not choose it.
    let out = Command::new("/usr/bin/pkexec")
        .args(["/bin/sh", "-c", script, "fernsicht"])
        .args(args)
        .output()
        .map_err(|e| {
            Failure::new(
                FailureCode::PkexecMissing,
                format!("pkexec is missing: {e}"),
            )
        })?;
    match out.status.code() {
        Some(0) => Ok(()),
        // Dismissed or not authorized.
        Some(126 | 127) => Err(Failure::new(FailureCode::Cancelled, "cancelled").into()),
        _ => anyhow::bail!(
            "{}",
            String::from_utf8_lossy(&out.stderr)
                .lines()
                .last()
                .unwrap_or("failed")
        ),
    }
}

/// Installs (or updates) the host this AppImage carries as the service.
pub fn install() -> anyhow::Result<()> {
    let (appimage, _) = bundle().context("not running from the AppImage")?;
    let path = appimage.to_str().context("odd AppImage path")?;
    let offset = squashfs_offset(&appimage).unwrap_or(0).to_string();
    as_root(INSTALL_SCRIPT, &[path, &unit(), &offset])
}

/// Removes the service and the installed host.
pub fn uninstall() -> anyhow::Result<()> {
    as_root(UNINSTALL_SCRIPT, &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unit_starts_the_unpacked_host_with_its_viewer() {
        let u = unit();
        let exec = u.lines().find(|l| l.starts_with("ExecStart=")).unwrap();
        assert_eq!(
            exec,
            "ExecStart=/opt/fernsicht/app/usr/bin/fernsicht-host-agent --capture kms \
             --encoder auto --input --web-root /opt/fernsicht/app/usr/lib/Fernsicht/viewer"
        );
        // Everything else as in packaging/fernsicht-host-agent.service.
        assert!(u.contains("StateDirectory=fernsicht"));
        assert!(u.contains("WantedBy=multi-user.target"));
        assert_eq!(u.matches("ExecStart=").count(), 1);
        assert_eq!(
            exec_start(&u).unwrap(),
            Path::new("/opt/fernsicht/app/usr/bin/fernsicht-host-agent")
        );
        assert_eq!(exec_start("[Unit]\n"), None);
    }

    #[test]
    fn a_host_installed_as_a_package_is_found_and_the_apps_unit_wins() {
        let package = "ExecStart=/usr/lib/fernsicht-host/bin/fernsicht-host-agent\n";
        let only_package = |path: &str| (path == PACKAGED_UNIT_PATH).then(|| package.to_owned());
        assert_eq!(installed_unit(only_package).as_deref(), Some(package));
        let both =
            |path: &str| (path == UNIT_PATH || path == PACKAGED_UNIT_PATH).then(|| path.to_owned());
        assert_eq!(installed_unit(both).as_deref(), Some(UNIT_PATH));
        assert_eq!(installed_unit(|_| None), None);
        // Where the package puts it.
        let nfpm = include_str!("../../../packaging/nfpm.yaml");
        assert!(nfpm.contains(&format!("dst: {PACKAGED_UNIT_PATH}")));
    }

    #[test]
    fn the_service_has_the_programs_name_and_the_old_one_goes() {
        assert_eq!(SERVICE, "fernsicht-host-agent.service");
        assert!(INSTALL_SCRIPT.contains("systemctl enable fernsicht-host-agent.service"));
        // An update from before the rename: the old unit is removed.
        assert!(INSTALL_SCRIPT.contains(&format!("rm -f {OLD_UNIT_PATH}")));
        for unit in [OLD_UNIT_PATH, UNIT_PATH] {
            let name = unit.rsplit('/').next().unwrap();
            assert!(UNINSTALL_SCRIPT.contains(name));
        }
    }

    #[test]
    fn the_appimage_payload_starts_after_its_elf_runtime() {
        // An ELF64 LE header with 10 section headers of 64 bytes at 1000.
        let mut head = [0u8; 64];
        head[..4].copy_from_slice(b"\x7fELF");
        head[4] = 2;
        head[5] = 1;
        head[0x28..0x30].copy_from_slice(&1000u64.to_le_bytes());
        head[0x3a..0x3c].copy_from_slice(&64u16.to_le_bytes());
        head[0x3c..0x3e].copy_from_slice(&10u16.to_le_bytes());
        assert_eq!(elf_end(&head), Some(1640));
        // A file with the squashfs there.
        let file = std::env::temp_dir().join(format!("fernsicht-appimage-{}", std::process::id()));
        let mut bytes = head.to_vec();
        bytes.resize(1640, 0);
        bytes.extend_from_slice(b"hsqs....");
        std::fs::write(&file, &bytes).unwrap();
        assert_eq!(squashfs_offset(&file), Some(1640));
        // Not there: unknown, and the script falls back.
        bytes[1640] = b'x';
        std::fs::write(&file, &bytes).unwrap();
        assert_eq!(squashfs_offset(&file), None);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(elf_end(b"#!/bin/sh"), None);
    }

    #[test]
    fn versions_are_read() {
        assert_eq!(
            parse_version("fernsicht-host-agent 0.3.1\n").as_deref(),
            Some("0.3.1")
        );
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("error: something"), None);
    }

    #[test]
    fn the_scripts_are_valid_shell() {
        for script in [INSTALL_SCRIPT, UNINSTALL_SCRIPT] {
            let ok = Command::new("sh")
                .args(["-n", "-c", script])
                .status()
                .unwrap()
                .success();
            assert!(ok, "{script}");
        }
    }

    #[test]
    fn outside_an_appimage_nothing_can_be_installed() {
        // Tests do not run from an AppImage.
        let s = status();
        assert!(!s.can_install);
        assert_eq!(s.bundled, None);
        assert!(install().is_err());
    }
}
