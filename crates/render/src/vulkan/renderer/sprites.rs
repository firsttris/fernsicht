//! What lies over the picture: the host's pointer, which scales with it,
//! and the window's panels, pixel for pixel. Each has its own texture,
//! uploaded only when its image changes.

use ash::vk;
use fernsicht_capture::CursorImage;

use super::{RenderError, Renderer};
use crate::colour::cursor_push;
use crate::vulkan::import;
use crate::{Over, PANELS};

/// The pointer (slot 0) and the panels.
pub(super) const SPRITES: usize = 1 + PANELS;

/// An image on the GPU, with its staging buffer.
pub(super) struct Sprite {
    serial: u32,
    width: u32,
    height: u32,
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
    set: vk::DescriptorSet,
    staging: vk::Buffer,
    staging_memory: vk::DeviceMemory,
    mapped: *mut u8,
}

/// Where a sprite goes.
#[derive(Clone, Copy, Debug)]
pub(super) enum Place {
    /// At `pos` on the host's screen of `screen` pixels: on the picture,
    /// scaled with it.
    Picture { pos: (i32, i32), screen: (u32, u32) },
    /// At these pixels of the window.
    Window(i32, i32),
}

/// A sprite to draw in this frame.
#[derive(Clone, Copy, Debug)]
pub(super) struct Draw {
    pub(super) slot: usize,
    /// Its image was staged anew and has to be copied to the GPU first.
    pub(super) upload: bool,
    place: Place,
}

/// Push constants (scale, offset) placing the pointer on the video. The
/// video covers `video` (NDC half-size, centred); the pointer image of
/// `size` sits at `pos` on a screen of `screen` pixels.
pub fn cursor_rect(
    video: [f32; 2],
    pos: (i32, i32),
    size: (u32, u32),
    screen: (u32, u32),
) -> [f32; 4] {
    let (sw, sh) = (screen.0.max(1) as f32, screen.1.max(1) as f32);
    let sx = video[0] * size.0 as f32 / sw;
    let sy = video[1] * size.1 as f32 / sh;
    let left = -video[0] + 2.0 * video[0] * pos.0 as f32 / sw;
    let top = -video[1] + 2.0 * video[1] * pos.1 as f32 / sh;
    [sx, sy, left + sx, top + sy]
}

impl Renderer {
    /// Makes the images of `over` textures; what to draw, in order.
    pub(super) fn stage_sprites(
        &mut self,
        over: Over<'_>,
    ) -> Result<[Option<Draw>; SPRITES], RenderError> {
        let mut draws = [None; SPRITES];
        // Panels first, the pointer on top of them.
        for (i, panel) in over.panels.iter().take(PANELS).enumerate() {
            let Some(p) = panel else { continue };
            let slot = 1 + i;
            draws[i] = Some(Draw {
                slot,
                upload: self.stage_sprite(slot, p.serial, &p.image)?,
                place: Place::Window(p.x, p.y),
            });
        }
        if let Some(c) = over.pointer {
            draws[PANELS] = Some(Draw {
                slot: 0,
                upload: self.stage_sprite(0, c.serial, &c.image)?,
                place: Place::Picture {
                    pos: (c.x, c.y),
                    screen: (c.screen_width, c.screen_height),
                },
            });
        }
        Ok(draws)
    }

    /// Makes `img` the texture in `slot`; `true` when it has to be copied
    /// to the GPU in this frame.
    fn stage_sprite(
        &mut self,
        slot: usize,
        serial: u32,
        img: &CursorImage,
    ) -> Result<bool, RenderError> {
        let (w, h) = (img.width, img.height);
        let len = w as usize * h as usize * 4;
        if w == 0 || h == 0 || img.pixels.len() < len {
            return Err(RenderError::Other("broken image over the picture".into()));
        }
        let kept = self.sprites[slot].as_ref();
        if kept.is_some_and(|t| t.serial == serial) {
            return Ok(false);
        }
        if kept.is_none_or(|t| (t.width, t.height) != (w, h)) {
            self.drop_sprite(slot);
            // BGRA in memory = DRM ARGB8888; sampled as RGBA by the shader.
            let format = vk::Format::B8G8R8A8_UNORM;
            let (image, memory) = import::device_image(
                &self.gpu,
                format,
                w,
                h,
                vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED,
            )
            .map_err(RenderError::Other)?;
            let view = import::view(&self.gpu, image, format).map_err(RenderError::Other)?;
            let set = self.descriptor_set([view, view])?;
            let (staging, staging_memory, mapped) =
                import::host_buffer(&self.gpu, len as u64, vk::BufferUsageFlags::TRANSFER_SRC)
                    .map_err(RenderError::Other)?;
            self.sprites[slot] = Some(Sprite {
                serial,
                width: w,
                height: h,
                image,
                memory,
                view,
                set,
                staging,
                staging_memory,
                mapped,
            });
        }
        let tex = self.sprites[slot].as_mut().expect("just created");
        // SAFETY: the mapping holds len bytes; the GPU is idle on it.
        unsafe { std::ptr::copy_nonoverlapping(img.pixels.as_ptr(), tex.mapped, len) };
        tex.serial = serial;
        Ok(true)
    }

    /// Copies a staged image into its texture.
    ///
    /// # Safety
    /// `cmd` is recording, outside a rendering scope.
    pub(super) unsafe fn record_upload(&self, cmd: vk::CommandBuffer, slot: usize) {
        let d = &self.gpu.device;
        let tex = self.sprites[slot].as_ref().expect("staged");
        let color = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .level_count(1)
            .layer_count(1);
        let barrier = |old, new, src_access, dst_access| {
            vk::ImageMemoryBarrier::default()
                .image(tex.image)
                .old_layout(old)
                .new_layout(new)
                .src_access_mask(src_access)
                .dst_access_mask(dst_access)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .subresource_range(color)
        };
        let copy = vk::BufferImageCopy::default()
            .image_subresource(
                vk::ImageSubresourceLayers::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .layer_count(1),
            )
            .image_extent(vk::Extent3D {
                width: tex.width,
                height: tex.height,
                depth: 1,
            });
        // SAFETY: the caller's; the texture is alive until the frame's
        // fence has signalled.
        unsafe {
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier(
                    vk::ImageLayout::UNDEFINED,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    vk::AccessFlags::empty(),
                    vk::AccessFlags::TRANSFER_WRITE,
                )],
            );
            d.cmd_copy_buffer_to_image(
                cmd,
                tex.staging,
                tex.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[copy],
            );
            d.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier(
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                    vk::AccessFlags::TRANSFER_WRITE,
                    vk::AccessFlags::SHADER_READ,
                )],
            );
        }
    }

    /// Draws a sprite over the picture, which covers `video` (NDC
    /// half-size) of a window of `window` pixels.
    ///
    /// # Safety
    /// As [`Self::record_quad`].
    pub(super) unsafe fn record_sprite(
        &self,
        cmd: vk::CommandBuffer,
        pipeline: vk::Pipeline,
        draw: &Draw,
        video: [f32; 2],
        window: (u32, u32),
    ) {
        let tex = self.sprites[draw.slot].as_ref().expect("staged");
        let size = (tex.width, tex.height);
        let rect = match draw.place {
            Place::Picture { pos, screen } => cursor_rect(video, pos, size, screen),
            // The window as a picture of its own size.
            Place::Window(x, y) => cursor_rect([1.0, 1.0], (x, y), size, window),
        };
        // SAFETY: the caller's.
        unsafe { self.record_quad(cmd, pipeline, tex.set, &cursor_push(rect)) };
    }

    pub(super) fn drop_sprite(&mut self, slot: usize) {
        if let Some(t) = self.sprites[slot].take()
            && !self.gpu.is_lost()
        {
            let d = &self.gpu.device;
            // SAFETY: idle (every frame waits), owned by us.
            unsafe {
                let _ = d.free_descriptor_sets(self.pool, &[t.set]);
                d.destroy_image_view(t.view, None);
                d.destroy_image(t.image, None);
                d.free_memory(t.memory, None);
                d.unmap_memory(t.staging_memory);
                d.destroy_buffer(t.staging, None);
                d.free_memory(t.staging_memory, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_placement_follows_the_scaled_video() {
        // Full-size video, screen = video: a 64×64 pointer at the top-left
        // corner of a 640×480 screen spans x -1..-0.8, y -1..-0.733.
        let [sx, sy, ox, oy] = cursor_rect([1.0, 1.0], (0, 0), (64, 64), (640, 480));
        assert!((sx - 0.1).abs() < 1e-6 && (sy - 64.0 / 480.0).abs() < 1e-6);
        assert!((ox - sx + 1.0).abs() < 1e-6 && (oy - sy + 1.0).abs() < 1e-6);
        // Letterboxed video (half the height): the pointer shrinks with it.
        let [_, sy2, _, oy2] = cursor_rect([1.0, 0.5], (0, 240), (64, 64), (640, 480));
        assert!((sy2 - sy / 2.0).abs() < 1e-6);
        assert!((oy2 - sy2).abs() < 1e-6, "screen middle is NDC 0");
    }
}
