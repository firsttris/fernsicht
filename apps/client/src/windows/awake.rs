//! Keeps this computer's screen on while the session window is open.

use windows_sys::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};
use winit::window::Window;

/// Held as long as the screen shall stay on, by the thread that asked.
pub struct KeepAwake(());

impl KeepAwake {
    pub fn new(_window: &Window) -> Option<Self> {
        // SAFETY: a plain call; what it sets ends with the thread.
        let before = unsafe {
            SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED)
        };
        if before == 0 {
            log::info!("this screen may go dark during the session");
            return None;
        }
        Some(Self(()))
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        // SAFETY: as above.
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    }
}
