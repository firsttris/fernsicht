//! Windows takes Win, Alt+Tab, Alt+Esc, Ctrl+Esc and Alt+F4 before the
//! window. A keyboard hook sees them earlier: it keeps them from Windows and
//! hands them to the window as plain keys, which go to the host like all
//! others. (Ctrl+Alt+Del and Win+L stay with Windows; no program gets them.)

use std::sync::atomic::{AtomicIsize, Ordering};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_F4, VK_LWIN, VK_RWIN, VK_TAB,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, LLKHF_EXTENDED, LLKHF_UP,
    PostMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP,
};
use winit::window::Window;

/// The window the keys go to; the hook has no other way to know. 0: none.
static TARGET: AtomicIsize = AtomicIsize::new(0);

/// Whether Windows would do something with the key itself.
fn is_windows_own(vk: u16, alt: bool, ctrl: bool) -> bool {
    match vk {
        VK_LWIN | VK_RWIN => true,
        VK_TAB | VK_F4 => alt,
        VK_ESCAPE => alt || ctrl,
        _ => false,
    }
}

/// What comes with `WM_KEYDOWN` and `WM_KEYUP` beside the key: one press,
/// where the key is, and for a release that it was down before.
fn key_details(scancode: u32, extended: bool, up: bool) -> isize {
    let up = if up { 0b11 << 30 } else { 0 };
    (1 | (scancode & 0xff) << 16 | u32::from(extended) << 24 | up) as i32 as isize
}

unsafe extern "system" fn hook(code: i32, message: WPARAM, details: LPARAM) -> LRESULT {
    let target = TARGET.load(Ordering::Relaxed);
    if code == HC_ACTION as i32 && target != 0 {
        // SAFETY: for HC_ACTION it points at this (LowLevelKeyboardProc).
        let key = unsafe { &*(details as *const KBDLLHOOKSTRUCT) };
        // SAFETY: a plain query.
        let ctrl = unsafe { GetAsyncKeyState(VK_CONTROL.into()) } < 0;
        let vk = key.vkCode as u16;
        if is_windows_own(vk, key.flags & LLKHF_ALTDOWN != 0, ctrl) {
            let up = key.flags & LLKHF_UP != 0;
            let how = key_details(key.scanCode, key.flags & LLKHF_EXTENDED != 0, up);
            let message = if up { WM_KEYUP } else { WM_KEYDOWN };
            // SAFETY: a message without pointers.
            unsafe { PostMessageW(target as HWND, message, vk.into(), how) };
            return 1;
        }
    }
    // SAFETY: passed on as it came.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, message, details) }
}

pub struct ShortcutLock {
    window: isize,
    hook: Option<HHOOK>,
}

impl ShortcutLock {
    /// For `window`, on the thread that runs its event loop: the hook is
    /// called from there.
    pub fn new(window: &Window) -> Option<Self> {
        match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(w) => Some(Self {
                window: w.hwnd.get(),
                hook: None,
            }),
            _ => None,
        }
    }

    /// Passes system shortcuts to the window (`true`) or gives them back.
    pub fn set(&mut self, on: bool) {
        if on == self.hook.is_some() {
            return;
        }
        if !on {
            self.let_go();
            return;
        }
        TARGET.store(self.window, Ordering::Relaxed);
        // SAFETY: a hook procedure of this program, for all threads.
        let hook = unsafe {
            SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(hook),
                GetModuleHandleW(std::ptr::null()),
                0,
            )
        };
        if hook.is_null() {
            let e = std::io::Error::last_os_error();
            log::warn!("system shortcuts: {e}");
            return;
        }
        self.hook = Some(hook);
        log::info!(
            "system shortcuts (Win, Alt+Tab, …) go to the host; Ctrl+Alt+Shift+F leaves fullscreen"
        );
    }

    fn let_go(&mut self) {
        if let Some(hook) = self.hook.take() {
            TARGET.store(0, Ordering::Relaxed);
            // SAFETY: ours, taken away once.
            unsafe { UnhookWindowsHookEx(hook) };
        }
    }
}

impl Drop for ShortcutLock {
    fn drop(&mut self) {
        self.let_go();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_windows_would_take_is_kept_from_it() {
        assert!(is_windows_own(VK_LWIN, false, false));
        assert!(is_windows_own(VK_TAB, true, false) && !is_windows_own(VK_TAB, false, true));
        assert!(is_windows_own(VK_ESCAPE, false, true) && !is_windows_own(VK_ESCAPE, false, false));
        assert!(!is_windows_own(0x41, true, true), "A");
    }

    #[test]
    fn a_key_says_where_it_is() {
        // Left Win: 0xE05B, pressed and let go (WM_KEYUP's lParam).
        assert_eq!(key_details(0x5b, true, false), 0x015b_0001);
        assert_eq!(key_details(0x5b, true, true) as u32, 0xc15b_0001);
    }
}
