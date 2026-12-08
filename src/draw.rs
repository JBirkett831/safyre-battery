//! Drawing the drop with OpenGL ES 3: one full-window quad, one shader,
//! and the percent as a texture.
//!
//! GL calls are `unsafe` in glow; they are allowed in this module only.
#![allow(unsafe_code)]

use std::path::Path;

use anyhow::{Context as _, anyhow};
use glow::HasContext;

use crate::water::COLUMNS;

/// Safyre's font.
const INTER: &str = "/usr/share/fonts/rsms-inter-fonts/Inter-Regular.ttf";
/// Text height as a share of the window.
const TEXT_HEIGHT: f32 = 0.22;
/// Inter's cap height (and its digits' height), per em.
const CAP_HEIGHT: f32 = 0.727;
pub const MAX_BUBBLES: usize = 12;

/// What the water shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fill {
    Empty,
    Surface,
    Full,
}

struct Uniforms {
    size: Option<glow::UniformLocation>,
    h: Option<glow::UniformLocation>,
    mode: Option<glow::UniformLocation>,
    bubbles: Option<glow::UniformLocation>,
    n_bubbles: Option<glow::UniformLocation>,
    text_rect: Option<glow::UniformLocation>,
}

/// The percent's texture: its string and pixel size, its size and baseline.
struct Label {
    key: (String, u32),
    tex: glow::Texture,
    w: f32,
    h: f32,
    baseline: f32,
}

pub struct Renderer {
    gl: glow::Context,
    program: glow::Program,
    vao: glow::VertexArray,
    u: Uniforms,
    font: Option<fontdue::Font>,
    label: Option<Label>,
}

impl Renderer {
    pub fn new(gl: glow::Context) -> anyhow::Result<Renderer> {
        // SAFETY: the context is current on this thread (made so by `gpu`),
        // and every object created here is used only with it.
        unsafe {
            let program = gl.create_program().map_err(|e| anyhow!(e))?;
            let mut shaders = Vec::new();
            for (kind, src) in [
                (glow::VERTEX_SHADER, include_str!("shaders/quad.vert")),
                (glow::FRAGMENT_SHADER, include_str!("shaders/water.frag")),
            ] {
                let s = gl.create_shader(kind).map_err(|e| anyhow!(e))?;
                gl.shader_source(s, src);
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    return Err(anyhow!("shader: {}", gl.get_shader_info_log(s)));
                }
                gl.attach_shader(program, s);
                shaders.push(s);
            }
            gl.bind_attrib_location(program, 0, "corner");
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(anyhow!("link: {}", gl.get_program_info_log(program)));
            }
            for s in shaders {
                gl.detach_shader(program, s);
                gl.delete_shader(s);
            }
            let vao = gl.create_vertex_array().map_err(|e| anyhow!(e))?;
            gl.bind_vertex_array(Some(vao));
            let vbo = gl.create_buffer().map_err(|e| anyhow!(e))?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            let corners: [f32; 8] = [-1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0];
            let bytes: Vec<u8> = corners.iter().flat_map(|f| f.to_ne_bytes()).collect();
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 8, 0);
            let loc = |n: &str| gl.get_uniform_location(program, n);
            let u = Uniforms {
                size: loc("size"),
                h: loc("h"),
                mode: loc("mode"),
                bubbles: loc("bubbles"),
                n_bubbles: loc("n_bubbles"),
                text_rect: loc("text_rect"),
            };
            gl.use_program(Some(program));
            gl.uniform_1_i32(loc("text").as_ref(), 0);
            Ok::<_, anyhow::Error>(Renderer {
                gl,
                program,
                vao,
                u,
                font: load_font(),
                label: None,
            })
        }
        .context("setting up drawing")
    }

    /// Draw the drop on a window of `phys` pixels.
    pub fn draw(
        &mut self,
        phys: (u32, u32),
        heights: &[f32; COLUMNS],
        fill: Fill,
        bubbles: &[[f32; 3]],
        text: &str,
    ) {
        let (w, h) = (phys.0 as f32, phys.1 as f32);
        let px = TEXT_HEIGHT * w.min(h);
        self.set_label(text, px);
        let n = bubbles.len().min(MAX_BUBBLES);
        let mut flat = [0.0f32; MAX_BUBBLES * 3];
        for (dst, b) in flat.chunks_mut(3).zip(&bubbles[..n]) {
            dst.copy_from_slice(b);
        }
        let mode = match fill {
            Fill::Empty => -1,
            Fill::Surface => 0,
            Fill::Full => 1,
        };
        // Centre the digits (cap height), not the whole line box.
        let rect = self.label.as_ref().map_or([0.0, 0.0, 1.0, 1.0], |l| {
            [
                ((w - l.w) / 2.0).round(),
                (h / 2.0 - l.baseline + CAP_HEIGHT * px / 2.0).round(),
                l.w,
                l.h,
            ]
        });
        // SAFETY: context current; uniforms, the texture and the VAO belong
        // to it; the slices are the sizes the shader declares.
        unsafe {
            let gl = &self.gl;
            gl.viewport(0, 0, phys.0 as i32, phys.1 as i32);
            gl.disable(glow::BLEND);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.vao));
            gl.uniform_2_f32(self.u.size.as_ref(), w, h);
            gl.uniform_1_f32_slice(self.u.h.as_ref(), heights);
            gl.uniform_1_i32(self.u.mode.as_ref(), mode);
            gl.uniform_3_f32_slice(self.u.bubbles.as_ref(), &flat);
            gl.uniform_1_i32(self.u.n_bubbles.as_ref(), n as i32);
            gl.uniform_4_f32(
                self.u.text_rect.as_ref(),
                rect[0],
                rect[1],
                rect[2],
                rect[3],
            );
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, self.label.as_ref().map(|l| l.tex));
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        }
    }

    /// Rasterise `text` at `px` pixels, unless that is what's uploaded.
    fn set_label(&mut self, text: &str, px: f32) {
        let key = (text.to_string(), px.round() as u32);
        if self.label.as_ref().is_some_and(|l| l.key == key) {
            return;
        }
        if let Some(old) = self.label.take() {
            // SAFETY: the texture belongs to this context.
            unsafe { self.gl.delete_texture(old.tex) }
        }
        let Some(r) = self.font.as_ref().and_then(|f| raster(f, text, px)) else {
            return;
        };
        // SAFETY: context current; the pixel slice is width*height*4 bytes.
        let tex = unsafe {
            let gl = &self.gl;
            let Ok(tex) = gl.create_texture() else {
                return;
            };
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            for (p, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
            }
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA as i32,
                r.width as i32,
                r.height as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&r.rgba)),
            );
            tex
        };
        self.label = Some(Label {
            key,
            tex,
            w: r.width as f32,
            h: r.height as f32,
            baseline: r.baseline,
        });
    }
}

fn load_font() -> Option<fontdue::Font> {
    let font = std::fs::read(Path::new(INTER))
        .ok()
        .and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok());
    if font.is_none() {
        eprintln!("safyre-battery: no font at {INTER}, the percent won't show");
    }
    font
}

/// A rasterised string: white RGBA pixels with coverage in alpha, its
/// baseline in pixels from the top.
struct Raster {
    width: u32,
    height: u32,
    baseline: f32,
    rgba: Vec<u8>,
}

/// `text` at `px` pixels (as safyre-files' text.rs).
fn raster(font: &fontdue::Font, text: &str, px: f32) -> Option<Raster> {
    let lm = font.horizontal_line_metrics(px)?;
    let baseline = lm.ascent.ceil() + 1.0;
    let height = (lm.ascent - lm.descent).ceil() as usize + 2;
    let mut width = 0.0;
    let mut prev = None;
    let mut glyphs = Vec::new();
    for c in text.chars() {
        if let Some(p) = prev {
            width += font.horizontal_kern(p, c, px).unwrap_or(0.0);
        }
        let (m, bitmap) = font.rasterize(c, px);
        glyphs.push((width, m, bitmap));
        width += m.advance_width;
        prev = Some(c);
    }
    let width = width.ceil() as usize + 2;
    if width <= 2 {
        return None;
    }
    let mut rgba = vec![0u8; width * height * 4];
    for (pen, m, bitmap) in glyphs {
        let x0 = (pen + m.xmin as f32).round() as i64 + 1;
        let y0 = (baseline - (m.height as f32 + m.ymin as f32)) as i64;
        for gy in 0..m.height {
            for gx in 0..m.width {
                let (x, y) = (x0 + gx as i64, y0 + gy as i64);
                if x < 0 || y < 0 || x >= width as i64 || y >= height as i64 {
                    continue;
                }
                let a = bitmap[gy * m.width + gx];
                let i = (y as usize * width + x as usize) * 4;
                let a = rgba[i + 3].saturating_add(a);
                rgba[i..i + 4].copy_from_slice(&[a, a, a, a]);
            }
        }
    }
    Some(Raster {
        width: width as u32,
        height: height as u32,
        baseline,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rasters_the_percent() {
        let Some(font) = load_font() else {
            return;
        };
        let r = raster(&font, "84%", 48.0).unwrap();
        assert!(r.width > 60 && r.height >= 48);
        assert!(r.rgba.chunks(4).any(|p| p[3] > 200));
        assert!(raster(&font, "", 48.0).is_none());
    }
}
