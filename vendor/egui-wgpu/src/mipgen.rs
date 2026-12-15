//! Shared GPU mipmap generator (render-pass `textureLoad` polyphase box filter).
//!
//! Used by both `egui-wgpu` (native GUI / 3D FX mipmaps) and `rustudio-render`
//! (3D part textures, SurfaceAppearance maps, emissive masks, and MaterialArrays).
//! Using `textureLoad` with exact polyphase weights handles non-power-of-two
//! (NPOT) dimensions without dropping odd edge texels, works on every wgpu
//! backend (Vulkan, Metal, DX12, OpenGL, WebGPU, WebGL2), and supports both
//! 2D textures and 2D texture array layers.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

/// Filtering and color-space mode for GPU mipmap generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MipMode {
    /// Hardware `Rgba8UnormSrgb` texture: linear-light polyphase box with
    /// alpha-weighted RGB (prevents dark halos around transparent cutouts/decals).
    SrgbAlphaWeighted,
    /// Hardware `Rgba8UnormSrgb` texture: unweighted linear-light polyphase box
    /// (for textures whose alpha is a tint mask rather than opacity).
    Srgb,
    /// Linear data texture (`Rgba8Unorm`, `Rg8Unorm`, etc.): unweighted
    /// polyphase box across all channels (normals, roughness, metalness, masks).
    Linear,
    /// Studio material albedo (`Rgba8Unorm`): RGB averaged as squares
    /// (`sqrt(sum(rgb² * w))`), alpha averaged linearly (tint mask / height).
    Squared,
    /// `Rgba8Unorm` holding premultiplied sRGB (egui GUI images): unpremultiply,
    /// linearize, alpha-weighted polyphase box, re-encode sRGB, re-premultiply.
    PremulSrgb,
    /// `Rgba8Unorm` holding straight (unpremultiplied) sRGB (3D FX particles,
    /// beams, trails): linearize, alpha-weighted polyphase box, re-encode sRGB.
    StraightSrgb,
}

impl MipMode {
    fn entry_point(self) -> &'static str {
        match self {
            Self::SrgbAlphaWeighted => "fs_srgb_alpha",
            Self::Srgb => "fs_srgb",
            Self::Linear => "fs_linear",
            Self::Squared => "fs_squared",
            Self::PremulSrgb => "fs_premul_srgb",
            Self::StraightSrgb => "fs_straight_srgb",
        }
    }
}

/// A queued GPU mipmap generation request.
#[derive(Clone, Debug)]
pub struct MipJob {
    pub texture: wgpu::Texture,
    pub array_layer: u32,
    pub mode: MipMode,
    /// Optional dirty region `[left, top, right, bottom]` in mip-0 texels.
    pub dirty: Option<[u32; 4]>,
}

/// Number of mip levels for a `width × height` texture down to `1 × 1`.
#[inline]
pub fn mip_level_count(width: u32, height: u32) -> u32 {
    32 - width.max(height).max(1).leading_zeros()
}

/// Registry of `epaint::TextureId`s uploaded to `egui-wgpu` as straight
/// (unpremultiplied) sRGB RGBA (3D FX textures) rather than egui's default
/// premultiplied sRGB RGBA.
static STRAIGHT_ALPHA_IDS: LazyLock<Mutex<HashSet<epaint::TextureId>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

/// Marks an egui texture as holding straight (unpremultiplied) RGBA so
/// `egui-wgpu` generates straight-alpha linear-light mipmaps for it.
pub fn mark_straight_alpha(id: epaint::TextureId) {
    if let Ok(mut set) = STRAIGHT_ALPHA_IDS.lock() {
        set.insert(id);
    }
}

/// Removes a texture from the straight-alpha registry when freed.
pub fn unmark_straight_alpha(id: epaint::TextureId) {
    if let Ok(mut set) = STRAIGHT_ALPHA_IDS.lock() {
        set.remove(&id);
    }
}

/// Returns whether `id` was marked as straight (unpremultiplied) RGBA.
pub fn is_straight_alpha(id: epaint::TextureId) -> bool {
    STRAIGHT_ALPHA_IDS
        .lock()
        .map_or(false, |set| set.contains(&id))
}

const MIPGEN_WGSL: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

struct AxisTaps {
    idx: vec3<i32>,
    w: vec3<f32>,
    count: i32,
}

fn axis_taps(dst_i: i32, src_len: i32, dst_len: i32) -> AxisTaps {
    if src_len <= 1 {
        return AxisTaps(vec3<i32>(0, 0, 0), vec3<f32>(1.0, 0.0, 0.0), 1);
    }
    if (src_len & 1) == 0 {
        return AxisTaps(
            vec3<i32>(dst_i * 2, dst_i * 2 + 1, 0),
            vec3<f32>(0.5, 0.5, 0.0),
            2,
        );
    }
    let n = f32(dst_len);
    let s = f32(src_len);
    let fi = f32(dst_i);
    return AxisTaps(
        vec3<i32>(dst_i * 2, dst_i * 2 + 1, dst_i * 2 + 2),
        vec3<f32>((n - fi) / s, n / s, (fi + 1.0) / s),
        3,
    );
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let s = max(c, vec3<f32>(0.0));
    let lo = s / 12.92;
    let hi = pow((s + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, s <= vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let l = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let lo = l * 12.92;
    let hi = 1.055 * pow(l, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, l <= vec3<f32>(0.0031308));
}

fn sample_linear(pos: vec4<f32>) -> vec4<f32> {
    let src_size = vec2<i32>(textureDimensions(src, 0));
    let dst_size = max(src_size / 2, vec2<i32>(1));
    let dst = vec2<i32>(pos.xy);
    let tx = axis_taps(dst.x, src_size.x, dst_size.x);
    let ty = axis_taps(dst.y, src_size.y, dst_size.y);
    var acc = vec4<f32>(0.0);
    for (var j = 0; j < ty.count; j++) {
        let wy = ty.w[j];
        let sy = ty.idx[j];
        for (var i = 0; i < tx.count; i++) {
            acc += textureLoad(src, vec2<i32>(tx.idx[i], sy), 0) * (tx.w[i] * wy);
        }
    }
    return acc;
}

@fragment
fn fs_linear(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return sample_linear(pos);
}

@fragment
fn fs_srgb(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return sample_linear(pos);
}

@fragment
fn fs_srgb_alpha(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let src_size = vec2<i32>(textureDimensions(src, 0));
    let dst_size = max(src_size / 2, vec2<i32>(1));
    let dst = vec2<i32>(pos.xy);
    let tx = axis_taps(dst.x, src_size.x, dst_size.x);
    let ty = axis_taps(dst.y, src_size.y, dst_size.y);
    var a_sum = 0.0;
    var rgb_w = vec3<f32>(0.0);
    var rgb_unw = vec3<f32>(0.0);
    for (var j = 0; j < ty.count; j++) {
        let wy = ty.w[j];
        let sy = ty.idx[j];
        for (var i = 0; i < tx.count; i++) {
            let w = tx.w[i] * wy;
            let c = textureLoad(src, vec2<i32>(tx.idx[i], sy), 0);
            let wa = w * c.a;
            a_sum += wa;
            rgb_w += c.rgb * wa;
            rgb_unw += c.rgb * w;
        }
    }
    let rgb = select(rgb_unw, rgb_w / max(a_sum, 1e-6), a_sum > 1e-6);
    return vec4<f32>(rgb, a_sum);
}

@fragment
fn fs_squared(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let src_size = vec2<i32>(textureDimensions(src, 0));
    let dst_size = max(src_size / 2, vec2<i32>(1));
    let dst = vec2<i32>(pos.xy);
    let tx = axis_taps(dst.x, src_size.x, dst_size.x);
    let ty = axis_taps(dst.y, src_size.y, dst_size.y);
    var rgb2 = vec3<f32>(0.0);
    var a_sum = 0.0;
    for (var j = 0; j < ty.count; j++) {
        let wy = ty.w[j];
        let sy = ty.idx[j];
        for (var i = 0; i < tx.count; i++) {
            let w = tx.w[i] * wy;
            let c = textureLoad(src, vec2<i32>(tx.idx[i], sy), 0);
            rgb2 += c.rgb * c.rgb * w;
            a_sum += c.a * w;
        }
    }
    return vec4<f32>(sqrt(max(rgb2, vec3<f32>(0.0))), a_sum);
}

@fragment
fn fs_premul_srgb(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let src_size = vec2<i32>(textureDimensions(src, 0));
    let dst_size = max(src_size / 2, vec2<i32>(1));
    let dst = vec2<i32>(pos.xy);
    let tx = axis_taps(dst.x, src_size.x, dst_size.x);
    let ty = axis_taps(dst.y, src_size.y, dst_size.y);
    var a_sum = 0.0;
    var rgb_lin_sum = vec3<f32>(0.0);
    for (var j = 0; j < ty.count; j++) {
        let wy = ty.w[j];
        let sy = ty.idx[j];
        for (var i = 0; i < tx.count; i++) {
            let w = tx.w[i] * wy;
            let c = textureLoad(src, vec2<i32>(tx.idx[i], sy), 0);
            let straight = select(vec3<f32>(0.0), clamp(c.rgb / max(c.a, 1e-6), vec3<f32>(0.0), vec3<f32>(1.0)), c.a > 1e-6);
            let lin = srgb_to_linear(straight);
            let wa = w * c.a;
            a_sum += wa;
            rgb_lin_sum += lin * wa;
        }
    }
    let out_lin = select(vec3<f32>(0.0), rgb_lin_sum / max(a_sum, 1e-6), a_sum > 1e-6);
    let out_srgb = linear_to_srgb(out_lin);
    return vec4<f32>(out_srgb * a_sum, a_sum);
}

@fragment
fn fs_straight_srgb(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let src_size = vec2<i32>(textureDimensions(src, 0));
    let dst_size = max(src_size / 2, vec2<i32>(1));
    let dst = vec2<i32>(pos.xy);
    let tx = axis_taps(dst.x, src_size.x, dst_size.x);
    let ty = axis_taps(dst.y, src_size.y, dst_size.y);
    var a_sum = 0.0;
    var rgb_w = vec3<f32>(0.0);
    var rgb_unw = vec3<f32>(0.0);
    for (var j = 0; j < ty.count; j++) {
        let wy = ty.w[j];
        let sy = ty.idx[j];
        for (var i = 0; i < tx.count; i++) {
            let w = tx.w[i] * wy;
            let c = textureLoad(src, vec2<i32>(tx.idx[i], sy), 0);
            let lin = srgb_to_linear(c.rgb);
            let wa = w * c.a;
            a_sum += wa;
            rgb_w += lin * wa;
            rgb_unw += lin * w;
        }
    }
    let out_lin = select(rgb_unw, rgb_w / max(a_sum, 1e-6), a_sum > 1e-6);
    return vec4<f32>(linear_to_srgb(out_lin), a_sum);
}
"#;

/// Propagates a dirty rectangle `[left, top, right, bottom]` from one mip level
/// to the next, accounting for up to 3-tap NPOT polyphase footprints.
fn next_dirty_rect(rect: [u32; 4], src_size: [u32; 2], dst_size: [u32; 2]) -> [u32; 4] {
    let axis = |lo: u32, hi: u32, src_len: u32, dst_len: u32| -> (u32, u32) {
        if dst_len <= 1 {
            return (0, 1);
        }
        let dst_lo = if src_len & 1 == 1 {
            (lo.saturating_sub(1) / 2).min(dst_len - 1)
        } else {
            (lo / 2).min(dst_len - 1)
        };
        let dst_hi = ((hi.saturating_sub(1) / 2) + 1).clamp(dst_lo + 1, dst_len);
        (dst_lo, dst_hi)
    };
    let (l, r) = axis(rect[0], rect[2], src_size[0], dst_size[0]);
    let (t, b) = axis(rect[1], rect[3], src_size[1], dst_size[1]);
    [l, t, r, b]
}

/// Reusable GPU mipmap generator with lazily cached per-`(format, mode)` pipelines.
pub struct MipGenerator {
    shader: wgpu::ShaderModule,
    bgl: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    pipelines: HashMap<(wgpu::TextureFormat, MipMode), wgpu::RenderPipeline>,
}

impl MipGenerator {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rustudio gpu mipgen"),
            source: wgpu::ShaderSource::Wgsl(MIPGEN_WGSL.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rustudio gpu mipgen"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rustudio gpu mipgen"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        Self {
            shader,
            bgl,
            layout,
            pipelines: HashMap::new(),
        }
    }

    fn pipeline(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        mode: MipMode,
        cache: Option<&wgpu::PipelineCache>,
    ) -> &wgpu::RenderPipeline {
        let key = (format, mode);
        let shader = &self.shader;
        let layout = &self.layout;
        self.pipelines.entry(key).or_insert_with(|| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("rustudio gpu mipgen"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: shader,
                    entry_point: Some(mode.entry_point()),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache,
            })
        })
    }

    /// Encodes mipmap generation for `job` into `encoder`.
    /// Level 0 must already contain valid texels before `encoder` is submitted.
    pub fn encode_job(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        job: &MipJob,
        cache: Option<&wgpu::PipelineCache>,
    ) {
        self.encode_layer(
            device,
            encoder,
            &job.texture,
            job.array_layer,
            job.mode,
            job.dirty,
            cache,
        );
    }

    /// Encodes mip levels `1..mip_level_count` for `array_layer` of `texture`.
    #[expect(clippy::too_many_arguments)]
    pub fn encode_layer(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        array_layer: u32,
        mode: MipMode,
        mut dirty: Option<[u32; 4]>,
        cache: Option<&wgpu::PipelineCache>,
    ) {
        let levels = texture.mip_level_count();
        if levels <= 1 {
            return;
        }
        let size = texture.size();
        let format = texture.format();
        // Ensure the pipeline exists before borrowing `self.bgl`.
        let _ = self.pipeline(device, format, mode, cache);
        let pipeline = &self.pipelines[&(format, mode)];
        let bgl = &self.bgl;

        let level_view = |level: u32| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_mip_level: level,
                mip_level_count: Some(1),
                base_array_layer: array_layer,
                array_layer_count: Some(1),
                ..Default::default()
            })
        };

        let mut src_size = [size.width.max(1), size.height.max(1)];
        for l in 1..levels {
            let dst_size = [(src_size[0] / 2).max(1), (src_size[1] / 2).max(1)];
            dirty = dirty.map(|r| next_dirty_rect(r, src_size, dst_size));
            src_size = dst_size;

            let src_view = level_view(l - 1);
            let dst_view = level_view(l);
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("rustudio gpu mipgen"),
                layout: bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&src_view),
                }],
            });

            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rustudio gpu mipgen"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dst_view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: if dirty.is_some() {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                        },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let Some([left, top, right, bottom]) = dirty {
                let l = left.min(dst_size[0].saturating_sub(1));
                let t = top.min(dst_size[1].saturating_sub(1));
                let r = right.min(dst_size[0]);
                let b = bottom.min(dst_size[1]);
                if r > l && b > t {
                    pass.set_scissor_rect(l, t, r - l, b - t);
                }
            }
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_rect_propagates_across_even_and_odd_levels() {
        // 5x5 -> 2x2: source texel 2 affects both dst 0 and dst 1.
        assert_eq!(next_dirty_rect([2, 2, 3, 3], [5, 5], [2, 2]), [0, 0, 2, 2]);
        // 8x8 -> 4x4: source [2, 4) affects dst [1, 2).
        assert_eq!(next_dirty_rect([2, 2, 4, 4], [8, 8], [4, 4]), [1, 1, 2, 2]);
        // Clamps down to 1x1 cleanly.
        assert_eq!(next_dirty_rect([0, 0, 2, 2], [2, 2], [1, 1]), [0, 0, 1, 1]);
    }
}
