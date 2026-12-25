//! Gamepads straight from the kernel (evdev).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fernsicht_proto::{InputEvent, MAX_PADS};

use super::{ABS_X, BTN_SOUTH, EV_ABS, EV_KEY, Mapping, PadState, is_own};

/// How often the device directory is looked at for new pads.
const RESCAN: Duration = Duration::from_secs(2);

const fn ioc_read(nr: u64, size: u64) -> libc::c_ulong {
    ((2 << 30) | (size << 16) | ((b'E' as u64) << 8) | nr) as libc::c_ulong
}

fn ioctl_buf(file: &File, request: libc::c_ulong, buf: &mut [u8]) -> bool {
    // SAFETY: an evdev read ioctl into `buf`, whose size is encoded in the
    // request by the callers.
    unsafe { libc::ioctl(file.as_raw_fd(), request, buf.as_mut_ptr()) >= 0 }
}

fn bit(bits: &[u8], n: u16) -> bool {
    bits.get(usize::from(n / 8))
        .is_some_and(|b| b >> (n % 8) & 1 == 1)
}

/// What an opened event device is, if it is a gamepad.
struct Probe {
    name: String,
    vendor: u16,
    product: u16,
    abs: BTreeMap<u16, (i32, i32)>,
}

fn probe(file: &File) -> Option<Probe> {
    let mut name = [0u8; 256];
    ioctl_buf(file, ioc_read(0x06, 256), &mut name);
    let name = String::from_utf8_lossy(name.split(|&b| b == 0).next().unwrap_or(&[])).into_owned();
    let mut id = [0u8; 8];
    ioctl_buf(file, ioc_read(0x02, 8), &mut id);
    let mut keys = [0u8; 96];
    let mut abs_bits = [0u8; 8];
    if !ioctl_buf(file, ioc_read(0x20 + u64::from(EV_KEY), 96), &mut keys)
        || !ioctl_buf(file, ioc_read(0x20 + u64::from(EV_ABS), 8), &mut abs_bits)
    {
        return None;
    }
    if !bit(&keys, BTN_SOUTH) || !bit(&abs_bits, ABS_X) {
        return None;
    }
    let mut abs = BTreeMap::new();
    for code in 0..0x20u16 {
        if !bit(&abs_bits, code) {
            continue;
        }
        // struct input_absinfo: value, minimum, maximum, fuzz, flat, resolution.
        let mut info = [0u8; 24];
        if ioctl_buf(file, ioc_read(0x40 + u64::from(code), 24), &mut info) {
            let get = |i: usize| i32::from_ne_bytes(info[i..i + 4].try_into().expect("4 bytes"));
            abs.insert(code, (get(4), get(8)));
        }
    }
    Some(Probe {
        name,
        vendor: u16::from_ne_bytes([id[2], id[3]]),
        product: u16::from_ne_bytes([id[4], id[5]]),
        abs,
    })
}

/// Whether a device uses the `xpad` layout (X and Y swapped): driven by
/// `xpad`, or an Xbox 360 pad (like the host's virtual one).
fn xpad_layout(path: &Path, vendor: u16, product: u16) -> bool {
    let driver = path
        .file_name()
        .map(|n| {
            Path::new("/sys/class/input")
                .join(n)
                .join("device/device/driver")
        })
        .and_then(|d| std::fs::read_link(d).ok());
    driver.is_some_and(|d| d.ends_with("xpad")) || (vendor, product) == (0x045e, 0x028e)
}

struct OpenPad {
    path: PathBuf,
    file: File,
    slot: u8,
    map: Mapping,
    state: PadState,
}

/// Reads the pads in `dir` from evdev until `stop`.
pub(super) fn read_pads(
    dir: &Path,
    skip_own: bool,
    stop: &AtomicBool,
    sink: &mut impl FnMut(InputEvent),
) {
    let mut pads: Vec<OpenPad> = Vec::new();
    let mut scanned: Option<Instant> = None;
    let mut buf = [0u8; 24 * 64];
    while !stop.load(Ordering::Relaxed) {
        if scanned.is_none_or(|t| t.elapsed() >= RESCAN) {
            scan(dir, skip_own, &mut pads);
            scanned = Some(Instant::now());
        }
        if pads.is_empty() {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        let mut fds: Vec<libc::pollfd> = pads
            .iter()
            .map(|p| libc::pollfd {
                fd: p.file.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        // SAFETY: `fds` is a valid array of pollfd for the call.
        unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 100) };
        let mut gone = Vec::new();
        for (i, p) in pads.iter_mut().enumerate() {
            if fds[i].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                gone.push(i);
                continue;
            }
            if fds[i].revents & libc::POLLIN == 0 {
                continue;
            }
            match p.file.read(&mut buf) {
                Ok(n) => {
                    for e in buf[..n].as_chunks::<24>().0 {
                        let kind = u16::from_ne_bytes([e[16], e[17]]);
                        let code = u16::from_ne_bytes([e[18], e[19]]);
                        let value = i32::from_ne_bytes([e[20], e[21], e[22], e[23]]);
                        p.state
                            .translate(&p.map, p.slot, kind, code, value, &mut *sink);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(_) => gone.push(i),
            }
        }
        for i in gone.into_iter().rev() {
            let mut p = pads.remove(i);
            log::info!("gamepad {} unplugged", p.slot + 1);
            for ev in p.state.release(p.slot) {
                sink(ev);
            }
        }
    }
}

/// Whether the evdev node at `path` (`/dev/input/event12`) is one of ours,
/// by the kernel's name for it (sysfs).
pub fn is_own_device(path: &str) -> bool {
    let Some(node) = Path::new(path).file_name() else {
        return false;
    };
    let name = Path::new("/sys/class/input").join(node).join("device/name");
    std::fs::read_to_string(name).is_ok_and(|n| is_own(n.trim()))
}

/// Opens pads that appeared since the last look.
fn scan(dir: &Path, skip_own: bool, pads: &mut Vec<OpenPad>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("event"))
        })
        .collect();
    paths.sort();
    for path in paths {
        if pads.iter().any(|p| p.path == path) {
            continue;
        }
        let Some(slot) = (0..MAX_PADS).find(|s| pads.iter().all(|p| p.slot != *s)) else {
            return;
        };
        // No access (not a device of ours to read): skip quietly.
        let Ok(file) = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
        else {
            continue;
        };
        let Some(probe) = probe(&file) else { continue };
        if skip_own && is_own(&probe.name) {
            continue;
        }
        let map = Mapping::new(&probe.abs, xpad_layout(&path, probe.vendor, probe.product));
        log::info!("gamepad {}: {} ({})", slot + 1, probe.name, path.display());
        pads.push(OpenPad {
            path,
            file,
            slot,
            map,
            state: PadState::default(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::Gamepads;
    use super::*;

    #[test]
    fn bits_and_ioctl_numbers() {
        assert!(bit(&[0b10], 1));
        assert!(!bit(&[0b10], 0));
        assert!(!bit(&[], 9));
        // EVIOCGNAME(256) and EVIOCGABS(0) as the kernel headers spell them.
        assert_eq!(ioc_read(0x06, 256), 0x8100_4506);
        assert_eq!(ioc_read(0x40, 24), 0x8018_4540);
    }

    #[test]
    fn a_directory_without_pads_is_fine() {
        let dir = std::env::temp_dir().join(format!("fernsicht-pads-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("event0"), b"not a device").unwrap();
        let mut pads = Vec::new();
        scan(&dir, true, &mut pads);
        assert!(pads.is_empty());
        scan(Path::new("/does/not/exist"), true, &mut pads);
        let g = Gamepads::start(dir.clone(), true, |_| {}).unwrap();
        std::thread::sleep(Duration::from_millis(150));
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
