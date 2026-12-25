//! Files dropped on the window: winit brings them on Windows.

use std::path::PathBuf;

use winit::window::Window;

pub struct Drops;

impl Drops {
    pub fn new(_window: &Window, _dropped: impl Fn(PathBuf) + Send + 'static) -> Option<Self> {
        None
    }
}
