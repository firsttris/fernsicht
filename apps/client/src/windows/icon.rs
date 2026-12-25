//! The window's icon, for the taskbar and Alt+Tab.

use winit::platform::windows::IconExtWindows;
use winit::window::Icon;

/// The program's icon: resource 1 (build.rs).
pub fn of_the_program() -> Option<Icon> {
    Icon::from_resource(1, None)
        .inspect_err(|e| log::debug!("the program's icon: {e}"))
        .ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_program_has_its_icon() {
        assert!(super::of_the_program().is_some());
    }
}
