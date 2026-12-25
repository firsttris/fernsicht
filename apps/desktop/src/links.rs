//! Opening the releases page in the user's browser.

/// Where new versions are.
const RELEASES: &str = "https://github.com/firsttris/fernsicht/releases/latest";

#[cfg(windows)]
pub fn open_releases() -> anyhow::Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, url) = (wide("open"), wide(RELEASES));
    let none = std::ptr::null();
    // SAFETY: both texts end with a zero and outlive the call.
    let done = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            url.as_ptr(),
            none,
            none,
            SW_SHOWNORMAL,
        )
    };
    // "If the function succeeds, it returns a value greater than 32."
    anyhow::ensure!(done as usize > 32, "opening {RELEASES}: {}", done as usize);
    Ok(())
}

/// The environment for a program outside the AppImage: the AppImage's
/// start script points library and plugin paths (`LD_LIBRARY_PATH`,
/// `GTK_PATH`, …) into itself, where the system's programs find the wrong
/// ones. Lists keep their other entries.
#[cfg(not(windows))]
fn outside_bundle(
    vars: impl Iterator<Item = (String, String)>,
    bundle: &str,
) -> Vec<(String, String)> {
    vars.filter_map(|(name, value)| {
        if !value.contains(bundle) {
            return Some((name, value));
        }
        let kept: Vec<&str> = value
            .split(':')
            .filter(|p| !p.is_empty() && !p.contains(bundle))
            .collect();
        (!kept.is_empty()).then(|| (name, kept.join(":")))
    })
    .collect()
}

#[cfg(not(windows))]
pub fn open_releases() -> anyhow::Result<()> {
    use std::process::{Command, Stdio};

    use anyhow::Context;

    let mut open = Command::new("xdg-open");
    if let Some(bundle) = std::env::var("APPDIR").ok().filter(|d| !d.is_empty()) {
        // Names or values that are not UTF-8 stay behind.
        let vars = std::env::vars_os()
            .filter_map(|(n, v)| Some((n.to_str()?.to_owned(), v.to_str()?.to_owned())));
        open.env_clear().envs(outside_bundle(vars, &bundle));
    }
    let mut child = open
        .arg(RELEASES)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .with_context(|| format!("xdg-open {RELEASES}"))?;
    // It may stay as long as the browser it started: reaped on the side.
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn programs_outside_do_not_get_the_bundles_paths() {
        let env = [
            ("HOME", "/home/a"),
            ("PATH", "/tmp/.mount_x/usr/bin:/usr/bin:/bin"),
            ("LD_LIBRARY_PATH", "/tmp/.mount_x/usr/lib:"),
            ("GTK_PATH", "/tmp/.mount_x/usr/lib/gtk-3.0"),
        ];
        let owned = env.iter().map(|(n, v)| (n.to_string(), v.to_string()));
        let clean = outside_bundle(owned, "/tmp/.mount_x");
        let get = |n: &str| clean.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
        assert_eq!(get("HOME"), Some("/home/a"));
        assert_eq!(get("PATH"), Some("/usr/bin:/bin"));
        assert_eq!(get("GTK_PATH"), None);
        assert_eq!(get("LD_LIBRARY_PATH"), None);
    }
}
