//! The video window: the renderer drawing into a swapchain.
//!
//! Present mode Mailbox (newest frame replaces a waiting one, no tearing),
//! else Immediate (may tear), else FIFO (vsync, adds up to a refresh of
//! latency). In gaming mode Immediate comes first: a frame shows the moment
//! it is drawn instead of at the next refresh (up to one refresh sooner,
//! ≈ 8 ms at 60 Hz), at the cost of tearing. On Wayland the compositor has
//! to allow it (`wp_tearing_control`; KWin does for full-screen windows),
//! else the driver offers no Immediate and Mailbox stays. The window is
//! created by the caller on the main thread (winit's rule); presenting
//! happens on the client's present thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ash::vk;
use fernsicht_codec::{DecodedFrame, Picture, PictureKind};
#[cfg(not(windows))]
use raw_window_handle::HasWindowHandle;
use raw_window_handle::{HandleError, HasDisplayHandle, WindowHandle};
use winit::window::Window;

use super::renderer::Target;
use super::{Gpu, Prefer, RenderError, Renderer};
use crate::{Over, Presenter};

/// The present mode for the lowest latency: without tearing (Mailbox)
/// first, or where `tearing` is allowed (gaming) without waiting for the
/// refresh (Immediate) first; FIFO, which every driver has, last.
pub fn pick_present_mode(available: &[vk::PresentModeKHR], tearing: bool) -> vk::PresentModeKHR {
    let order = if tearing {
        [vk::PresentModeKHR::IMMEDIATE, vk::PresentModeKHR::MAILBOX]
    } else {
        [vk::PresentModeKHR::MAILBOX, vk::PresentModeKHR::IMMEDIATE]
    };
    order
        .into_iter()
        .find(|m| available.contains(m))
        .unwrap_or(vk::PresentModeKHR::FIFO)
}

/// An 8-bit UNORM format: the shader writes display values directly.
pub fn pick_format(available: &[vk::SurfaceFormatKHR]) -> Option<vk::SurfaceFormatKHR> {
    [vk::Format::B8G8R8A8_UNORM, vk::Format::R8G8B8A8_UNORM]
        .into_iter()
        .find_map(|f| {
            available
                .iter()
                .find(|s| s.format == f && s.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR)
                .copied()
        })
}

struct Swapchain {
    handle: vk::SwapchainKHR,
    images: Vec<vk::Image>,
    views: Vec<vk::ImageView>,
    format: vk::Format,
    extent: vk::Extent2D,
    /// Signalled by acquire; one is enough because every frame waits for
    /// the GPU before the next acquire.
    acquired: vk::Semaphore,
    /// Per image: rendering done, the presentation engine may show it.
    rendered: Vec<vk::Semaphore>,
}

/// How long to wait for a free swapchain image before skipping a frame.
const ACQUIRE_TIMEOUT_NS: u64 = 100_000_000;

pub struct WindowPresenter {
    window: Arc<Window>,
    renderer: Renderer,
    surface_fn: ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
    swapchain: Option<Swapchain>,
    mode: vk::PresentModeKHR,
    /// Tearing allowed (gaming mode), as the window says; and what the
    /// swapchain was made for.
    tearing: Arc<AtomicBool>,
    tearing_now: bool,
    wants: PictureKind,
    title: String,
    pub presented: u64,
}

// SAFETY: Vulkan handles are plain ids, the window is Send + Sync; the
// presenter is used by one thread (&mut self).
unsafe impl Send for WindowPresenter {}

#[cfg(not(windows))]
fn handle_of(window: &Window) -> Result<WindowHandle<'_>, HandleError> {
    window.window_handle()
}

/// On Windows winit keeps the handle for the thread that runs the event
/// loop, as much in Win32 wants it there. Presenting does not.
#[cfg(windows)]
fn handle_of(window: &Window) -> Result<WindowHandle<'_>, HandleError> {
    use winit::platform::windows::WindowExtWindows;
    // SAFETY: only for a Vulkan surface, which any thread may create and
    // present to; the window lives as long as the presenter (an Arc).
    unsafe { window.window_handle_any_thread() }
}

impl WindowPresenter {
    /// A presenter for `window` on the GPU `prefer` names (the decoder's,
    /// so its pictures import without a copy). While `tearing` is set
    /// (gaming mode), frames show without waiting for the refresh.
    pub fn new(
        window: Arc<Window>,
        title: &str,
        prefer: Prefer,
        tearing: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let display = window
            .display_handle()
            .map_err(|e| format!("display handle: {e}"))?
            .as_raw();
        let handle = handle_of(&window)
            .map_err(|e| format!("window handle: {e}"))?
            .as_raw();
        let extensions = ash_window::enumerate_required_extensions(display)
            .map_err(|e| format!("surface extensions: {e}"))?;
        let gpu = Arc::new(Gpu::create(extensions, true, prefer)?);
        // SAFETY: the window outlives the surface (we hold an Arc).
        let surface = unsafe {
            ash_window::create_surface(&gpu.entry, &gpu.instance, display, handle, None)
                .map_err(|e| format!("create surface: {e}"))?
        };
        let surface_fn = ash::khr::surface::Instance::new(&gpu.entry, &gpu.instance);
        // SAFETY: valid physical device and surface.
        let supported = unsafe {
            surface_fn
                .get_physical_device_surface_support(gpu.physical, gpu.queue_family, surface)
                .unwrap_or(false)
        };
        if !supported {
            // SAFETY: created above.
            unsafe { surface_fn.destroy_surface(surface, None) };
            return Err(format!("{} cannot present to this window", gpu.name()));
        }
        let renderer = match Renderer::new(gpu.clone()) {
            Ok(r) => r,
            Err(e) => {
                // SAFETY: created above.
                unsafe { surface_fn.destroy_surface(surface, None) };
                return Err(e);
            }
        };
        log::info!(
            "window on {}{}",
            gpu.name(),
            if gpu.can_import_dmabuf() {
                ", decoded pictures stay on the GPU"
            } else {
                ", no DMA-BUF import: pictures go through the CPU"
            }
        );
        Ok(Self {
            wants: if gpu.can_import_dmabuf() {
                PictureKind::Gpu
            } else {
                PictureKind::Nv12
            },
            window,
            renderer,
            surface_fn,
            surface,
            swapchain: None,
            mode: vk::PresentModeKHR::FIFO,
            tearing,
            tearing_now: false,
            title: title.to_owned(),
            presented: 0,
        })
    }

    fn destroy_swapchain(&mut self) {
        let Some(sc) = self.swapchain.take() else {
            return;
        };
        let gpu = self.renderer.gpu();
        if gpu.is_lost() {
            // It may still use the images (Gpu::give_up).
            return;
        }
        let swapchain_fn = gpu.swapchain.as_ref().expect("created for a window");
        gpu.wait_idle();
        // SAFETY: the GPU is idle; owned by us.
        unsafe {
            for v in sc.views {
                gpu.device.destroy_image_view(v, None);
            }
            for s in sc.rendered {
                gpu.device.destroy_semaphore(s, None);
            }
            gpu.device.destroy_semaphore(sc.acquired, None);
            swapchain_fn.destroy_swapchain(sc.handle, None);
        }
    }

    /// (Re)creates the swapchain for the window's current size and mode
    /// (tearing or not). `false` when the window has no area (minimized).
    fn ensure_swapchain(&mut self) -> Result<bool, String> {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return Ok(false);
        }
        let tearing = self.tearing.load(Ordering::Relaxed);
        if tearing == self.tearing_now
            && self
                .swapchain
                .as_ref()
                .is_some_and(|s| (s.extent.width, s.extent.height) == (size.width, size.height))
        {
            return Ok(true);
        }
        let old = self
            .swapchain
            .as_ref()
            .map_or(vk::SwapchainKHR::null(), |s| s.handle);
        let gpu = self.renderer.gpu().clone();
        let swapchain_fn = gpu.swapchain.as_ref().expect("created for a window");
        let e = |what: &'static str| move |e: vk::Result| format!("{what}: {e}");
        // SAFETY: surface and device are valid; new objects are owned by the
        // new Swapchain value, the old swapchain is retired below.
        unsafe {
            let caps = self
                .surface_fn
                .get_physical_device_surface_capabilities(gpu.physical, self.surface)
                .map_err(e("surface capabilities"))?;
            let formats = self
                .surface_fn
                .get_physical_device_surface_formats(gpu.physical, self.surface)
                .map_err(e("surface formats"))?;
            let modes = self
                .surface_fn
                .get_physical_device_surface_present_modes(gpu.physical, self.surface)
                .map_err(e("present modes"))?;
            let format = pick_format(&formats).ok_or("no 8-bit UNORM surface format")?;
            self.mode = pick_present_mode(&modes, tearing);
            self.tearing_now = tearing;
            let extent = if caps.current_extent.width != u32::MAX {
                caps.current_extent
            } else {
                vk::Extent2D {
                    width: size
                        .width
                        .clamp(caps.min_image_extent.width, caps.max_image_extent.width),
                    height: size
                        .height
                        .clamp(caps.min_image_extent.height, caps.max_image_extent.height),
                }
            };
            // Mailbox needs a spare image to replace; keep the count minimal
            // otherwise, every queued image is latency.
            let mut count = caps.min_image_count.max(2);
            if self.mode == vk::PresentModeKHR::MAILBOX {
                count = count.max(3);
            }
            if caps.max_image_count > 0 {
                count = count.min(caps.max_image_count);
            }
            let handle = swapchain_fn
                .create_swapchain(
                    &vk::SwapchainCreateInfoKHR::default()
                        .surface(self.surface)
                        .min_image_count(count)
                        .image_format(format.format)
                        .image_color_space(format.color_space)
                        .image_extent(extent)
                        .image_array_layers(1)
                        .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
                        .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                        .pre_transform(caps.current_transform)
                        .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
                        .present_mode(self.mode)
                        .clipped(true)
                        .old_swapchain(old),
                    None,
                )
                .map_err(e("create swapchain"))?;
            self.destroy_swapchain();
            // Views and semaphores for the new images; what was made is
            // destroyed again if a step fails, the swapchain with it (a
            // surface takes only one: every later try would fail with
            // ERROR_NATIVE_WINDOW_IN_USE_KHR).
            let mut views = Vec::new();
            let mut rendered = Vec::new();
            let mut acquired = vk::Semaphore::null();
            let built = (|| -> Result<Vec<vk::Image>, String> {
                let images = swapchain_fn
                    .get_swapchain_images(handle)
                    .map_err(e("swapchain images"))?;
                for &image in &images {
                    views.push(super::import::view(&gpu, image, format.format)?);
                    rendered.push(
                        gpu.device
                            .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
                            .map_err(e("semaphore"))?,
                    );
                }
                acquired = gpu
                    .device
                    .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
                    .map_err(e("semaphore"))?;
                Ok(images)
            })();
            let images = match built {
                Ok(images) => images,
                Err(err) => {
                    for v in views {
                        gpu.device.destroy_image_view(v, None);
                    }
                    for s in rendered.into_iter().chain([acquired]) {
                        gpu.device.destroy_semaphore(s, None);
                    }
                    swapchain_fn.destroy_swapchain(handle, None);
                    return Err(err);
                }
            };
            log::info!(
                "swapchain {}×{}, {} images, {:?}",
                extent.width,
                extent.height,
                images.len(),
                self.mode
            );
            self.swapchain = Some(Swapchain {
                handle,
                images,
                views,
                format: format.format,
                extent,
                acquired,
                rendered,
            });
        }
        Ok(true)
    }

    fn draw(&mut self, picture: Option<&Picture<'_>>, over: Over<'_>) -> Result<(), RenderError> {
        let ensure = self.ensure_swapchain().map_err(RenderError::Other)?;
        if !ensure {
            return Ok(());
        }
        let gpu = self.renderer.gpu().clone();
        let swapchain_fn = gpu.swapchain.as_ref().expect("created for a window");
        let sc = self.swapchain.as_ref().expect("ensured");
        // Everything that can fail before an image is taken: an image
        // acquired and then not presented is lost to the swapchain, and its
        // semaphore stays signalled (VUID-vkAcquireNextImageKHR-semaphore-01286).
        let frame = self.renderer.prepare(picture, over, sc.format)?;
        // SAFETY: valid swapchain; the semaphore is unsignalled because the
        // previous frame was waited for.
        let acquired = unsafe {
            swapchain_fn.acquire_next_image(
                sc.handle,
                ACQUIRE_TIMEOUT_NS,
                sc.acquired,
                vk::Fence::null(),
            )
        };
        let index = match acquired {
            Ok((i, _suboptimal)) => i as usize,
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                // Resized under us: drop this frame, rebuild next time.
                self.destroy_swapchain();
                return Ok(());
            }
            // No image free (a hidden window whose compositor holds them):
            // skip this frame instead of blocking the present thread.
            Err(vk::Result::TIMEOUT | vk::Result::NOT_READY) => return Ok(()),
            Err(e) => return Err(RenderError::Other(format!("acquire: {e}"))),
        };
        let target = Target {
            image: sc.images[index],
            view: sc.views[index],
            format: sc.format,
            extent: sc.extent,
            final_layout: vk::ImageLayout::PRESENT_SRC_KHR,
        };
        let (handle, wait, done) = (sc.handle, sc.acquired, sc.rendered[index]);
        self.renderer
            .submit(frame, &target, Some(wait), Some(done), |_, _| {})?;
        let waits = [done];
        let swapchains = [handle];
        let indices = [index as u32];
        // SAFETY: the image was acquired and rendered above.
        let presented = unsafe {
            let _queue = gpu.queue_lock.lock();
            swapchain_fn.queue_present(
                gpu.queue,
                &vk::PresentInfoKHR::default()
                    .wait_semaphores(&waits)
                    .swapchains(&swapchains)
                    .image_indices(&indices),
            )
        };
        match presented {
            Ok(false) => {}
            Ok(true) | Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => self.destroy_swapchain(),
            Err(e) => return Err(RenderError::Other(format!("present: {e}"))),
        }
        Ok(())
    }
}

impl Presenter for WindowPresenter {
    fn wants(&self) -> Option<PictureKind> {
        Some(self.wants)
    }

    fn gpu(&self) -> Option<std::sync::Arc<fernsicht_gpu::Gpu>> {
        Some(self.renderer.gpu().clone())
    }

    fn gpu_lost(&self) -> bool {
        self.renderer.gpu().is_lost()
    }

    fn present(
        &mut self,
        _frame: &DecodedFrame,
        picture: Option<&Picture<'_>>,
        over: Over<'_>,
    ) -> Result<(), String> {
        match self.draw(picture, over) {
            Ok(()) => {
                self.presented += 1;
                Ok(())
            }
            Err(RenderError::Import(e)) if self.wants == PictureKind::Gpu => {
                // Not this buffer layout; from now on through the CPU.
                log::warn!("keeping decoded pictures on the GPU failed ({e}); using the CPU");
                self.wants = PictureKind::Nv12;
                self.renderer.forget_imports();
                Ok(())
            }
            Err(e) => Err(e.to_string()),
        }
    }

    fn settle(&mut self) {
        if let Err(e) = self.renderer.settle() {
            log::warn!("waiting for the GPU: {e}");
        }
    }

    fn overlay(&mut self, lines: &[String]) {
        // The first line is the glass-to-glass summary; it fits a title.
        if let Some(first) = lines.first() {
            self.window.set_title(&format!("{} · {first}", self.title));
        }
    }
}

impl Drop for WindowPresenter {
    fn drop(&mut self) {
        self.destroy_swapchain();
        if self.renderer.gpu().is_lost() {
            // The swapchain was left alive with it.
            return;
        }
        // SAFETY: the swapchain is gone, the surface is ours.
        unsafe { self.surface_fn.destroy_surface(self.surface, None) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowest_latency_present_mode_wins() {
        use vk::PresentModeKHR as M;
        assert_eq!(
            pick_present_mode(&[M::FIFO, M::IMMEDIATE, M::MAILBOX], false),
            M::MAILBOX
        );
        assert_eq!(
            pick_present_mode(&[M::FIFO, M::IMMEDIATE], false),
            M::IMMEDIATE
        );
        assert_eq!(pick_present_mode(&[M::FIFO], false), M::FIFO);
        assert_eq!(pick_present_mode(&[], false), M::FIFO);
        // Gaming: no waiting for the refresh where the driver offers it.
        let all = [M::FIFO, M::IMMEDIATE, M::MAILBOX];
        assert_eq!(pick_present_mode(&all, true), M::IMMEDIATE);
        assert_eq!(pick_present_mode(&[M::FIFO, M::MAILBOX], true), M::MAILBOX);
        assert_eq!(pick_present_mode(&[M::FIFO], true), M::FIFO);
    }

    #[test]
    fn unorm_formats_only() {
        let f = |format| vk::SurfaceFormatKHR {
            format,
            color_space: vk::ColorSpaceKHR::SRGB_NONLINEAR,
        };
        let srgb_only = [f(vk::Format::B8G8R8A8_SRGB)];
        assert_eq!(pick_format(&srgb_only), None);
        let both = [f(vk::Format::B8G8R8A8_SRGB), f(vk::Format::R8G8B8A8_UNORM)];
        assert_eq!(
            pick_format(&both).unwrap().format,
            vk::Format::R8G8B8A8_UNORM
        );
    }
}
