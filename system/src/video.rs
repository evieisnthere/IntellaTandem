//! Video out: presents the console's 640x480 framebuffer on the host display.
//!
//! The framebuffer is uploaded as a texture each frame and drawn through a
//! shader that keeps the 4:3 picture (black bars on wider screens) and applies
//! the look of the chosen AV cable on a CRT.

use std::sync::Arc;

use winit::event_loop::OwnedDisplayHandle;
use winit::window::Window;

use crate::config::{Crt, Picture, Signal};
use crate::gfx::{H, W};

const SHADER: &str = r#"
struct U {
    rect: vec4<f32>,   // picture rectangle on screen: x, y, w, h (pixels)
    mode: f32,         // 0 digital, 1 component, 2 s-video, 3 composite
    time: f32,
    crt: f32,          // TV effect strength: 0 off, 1 standard
    overlay: f32,      // 1: drawn over a PC game: straight alpha out, no TV effects
};
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> u: U;

struct VO { @builtin(position) pos: vec4<f32> };

@vertex
fn vs(@builtin(vertex_index) i: u32) -> VO {
    var p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    var o: VO;
    o.pos = vec4(p[i], 0.0, 1.0);
    return o;
}

fn src(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(tex, samp, uv, 0.0).rgb;
}

@fragment
fn fs(v: VO) -> @location(0) vec4<f32> {
    let uv = (v.pos.xy - u.rect.xy) / u.rect.zw;
    let outside = uv.x < 0.0 || uv.y < 0.0 || uv.x > 1.0 || uv.y > 1.0;
    if (u.overlay > 0.5) {
        // over a PC game: the console's pixels are premultiplied; the game shows through
        if (outside) {
            return vec4(0.0, 0.0, 0.0, 0.0);
        }
        return textureSampleLevel(tex, samp, uv, 0.0);
    }
    if (outside) {
        return vec4(0.0, 0.0, 0.0, 1.0);
    }
    var c = src(uv);
    if (u.mode < 0.5 && u.crt < 0.01) {
        return vec4(c, 1.0);
    }
    let texel = vec2(1.0 / 640.0, 1.0 / 480.0);
    if (u.mode > 1.5) {
        // Analog bandwidth: soften horizontally; composite also bleeds colour.
        let k = select(0.6, 1.4, u.mode > 2.5);
        let blur = (src(uv - vec2(texel.x * k, 0.0)) + c * 2.0 + src(uv + vec2(texel.x * k, 0.0))) * 0.25;
        c = blur;
        if (u.mode > 2.5) {
            let luma = dot(c, vec3(0.299, 0.587, 0.114));
            let wide = (src(uv - vec2(texel.x * 3.0, 0.0)) + src(uv + vec2(texel.x * 3.0, 0.0))) * 0.5;
            let chroma = wide - vec3(dot(wide, vec3(0.299, 0.587, 0.114)));
            c = vec3(luma) + chroma * 0.92;
            // faint dot crawl
            let crawl = sin((uv.x * 640.0 + uv.y * 480.0) * 3.14159 + u.time * 30.0);
            c += vec3(crawl * 0.012);
        }
    }
    // Scanlines: each source line is a bright beam with a darker gap.
    let line = fract(uv.y * 480.0) - 0.5;
    let beam = exp(-line * line * 9.0);
    let bright = max(max(c.r, c.g), c.b);
    let depth = clamp(0.32 * u.crt, 0.0, 0.6);
    c *= mix(1.0 - depth + depth * beam, 1.0, bright * 0.45);
    // Gentle tube vignette.
    let d = uv - vec2(0.5);
    c *= 1.0 - dot(d, d) * 0.32 * u.crt;
    return vec4(c * (1.0 + 0.06 * min(u.crt, 1.0)), 1.0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    rect: [f32; 4],
    mode: f32,
    time: f32,
    crt: f32,
    overlay: f32,
}

pub struct Video {
    pub window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    texture: wgpu::Texture,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
    /// Drawing over a PC game (see host.rs): transparent where nothing's drawn.
    pub overlay: bool,
}

impl Video {
    pub async fn new(window: Arc<Window>, display: OwnedDisplayHandle) -> Result<Video, String> {
        let instance = wgpu::Instance::new(
            wgpu::InstanceDescriptor::new_with_display_handle_from_env(Box::new(display)),
        );
        let surface = instance.create_surface(window.clone()).map_err(|e| e.to_string())?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .map_err(|e| e.to_string())?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("tandem"),
                required_limits: wgpu::Limits::downlevel_webgl2_defaults()
                    .using_resolution(adapter.limits()),
                ..Default::default()
            })
            .await
            .map_err(|e| e.to_string())?;

        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("surface not supported by adapter")?;
        config.present_mode = wgpu::PresentMode::AutoVsync;
        // Inside gamescope the window can be drawn over games, so it needs alpha.
        if crate::host::inside_gamescope() {
            let modes = surface.get_capabilities(&adapter).alpha_modes;
            if let Some(m) = [wgpu::CompositeAlphaMode::PreMultiplied, wgpu::CompositeAlphaMode::Inherit].into_iter().find(|m| modes.contains(m)) {
                config.alpha_mode = m;
            }
        }
        surface.configure(&device, &config);

        // Match the texture's colour space to the surface so values pass through.
        let tex_format = if config.format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("framebuffer"),
            size: wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: tex_format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: uniforms.as_entire_binding() },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("video out"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("video out"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });

        Ok(Video { window, surface, device, queue, config, texture, uniforms, bind_group, pipeline, overlay: false })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
        }
    }

    /// Upload the framebuffer (RGBA8, 640x480) and present it.
    pub fn present(&mut self, rgba: &[u8], signal: Signal, crt: Crt, picture: Picture, time: f32) {
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(W * 4),
                rows_per_image: Some(H),
            },
            wgpu::Extent3d { width: W, height: H, depth_or_array_layers: 1 },
        );

        // Largest 4:3 rectangle that fits, centred.
        let (sw, sh) = (self.config.width as f32, self.config.height as f32);
        let scale = (sw / W as f32).min(sh / H as f32);
        let (pw, ph) = match picture {
            Picture::Standard => (W as f32 * scale, H as f32 * scale),
            Picture::Stretch => (sw, sh),
        };
        let mode = match signal {
            Signal::Digital => 0.0,
            Signal::Component => 1.0,
            Signal::SVideo => 2.0,
            Signal::Composite => 3.0,
        };
        let u = Uniforms {
            rect: [((sw - pw) / 2.0).floor(), ((sh - ph) / 2.0).floor(), pw, ph],
            mode,
            time,
            crt: match crt {
                Crt::Off => 0.0,
                Crt::Low => 0.5,
                Crt::Standard => 1.0,
                Crt::Strong => 1.7,
            },
            overlay: if self.overlay { 1.0 } else { 0.0 },
        };
        self.queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));

        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            _ => return,
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("video out"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(if self.overlay { wgpu::Color::TRANSPARENT } else { wgpu::Color::BLACK }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);
        self.queue.present(frame);
    }
}
