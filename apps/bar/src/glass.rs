//! The panel's surface: macOS glass with a liquid chrome edge. The edge is Rune's liquid metal,
//! drawn in an `El::effect` slot; it flows while a request waits and holds still otherwise.

use rune::compose::{Compositor, DeviceKey, Frame};
use rune::render::KIND_EFFECT;
use rune::wgpu::TextureFormat;
use rune::{El, SystemMaterial, effect, el};
use rune_fx::{Fx, FxFrame, FxLayer, FxOptions, FxRenderer, FxSlot, LiquidMetalParams, Shape};

use crate::{Bar, ui::Palette};

const RADIUS: f32 = 12.0;
/// Width of the chrome edge, pt.
const EDGE_W: f32 = 2.0;
const EDGE: u32 = 1;

/// Put the panel's content (a full-size column with no fill) on glass.
pub fn surface(p: &Palette, content: El) -> El {
    el().key("surface").w_full().h_full().radius(RADIUS).clip_rounded(RADIUS)
        .system_material(SystemMaterial::Glass).fill(p.bg.alpha(0.62))
        .child(content)
        .child(effect(EDGE).absolute(0.0, 0.0).w_full().h_full().radius(RADIUS))
}

#[derive(Default)]
pub struct Edge {
    fx: Option<(DeviceKey, TextureFormat, FxRenderer)>,
    /// The edge's own clock, so it resumes where it stopped.
    phase: f64,
    last: f64,
    flowing: bool,
}

impl Compositor<Bar> for Edge {
    fn animating(&self) -> bool {
        self.flowing
    }

    fn draws_own(&self) -> bool {
        self.fx.is_some()
    }

    fn release_gpu(&mut self) {
        self.fx = None;
    }

    fn render(&mut self, f: &mut Frame<'_, Bar>) {
        let waiting = !f.rt.state.snap.approvals.is_empty();
        let now = f.rt.t;
        if self.flowing {
            self.phase += (now - self.last).clamp(0.0, 0.1);
        }
        self.last = now;

        let (mut at, mut layers, mut slots) = (Vec::new(), Vec::<FxLayer>::new(), Vec::new());
        for (n, i) in f.rt.instances.iter().enumerate().filter(|(_, i)| i.params[1] == KIND_EFFECT) {
            let k = i.params[3];
            let [x, y, w, h] = i.rect.map(|v| v / k);
            // Calm and broad: tight ripples break a thin edge into dashes.
            let chrome = LiquidMetalParams { scale: 360.0, flow: 0.25, contrast: 0.7, ..LiquidMetalParams::chrome() };
            at.push(n as u32);
            layers.push(Fx::fill(chrome.border(EDGE_W)).on(Shape::rounded(x, y, w, h, RADIUS)).at(self.phase as f32 + 4.0));
            slots.push(FxSlot::default().scale(k).clip(i.clip, i.fade));
        }
        self.flowing = waiting && !layers.is_empty();
        if layers.is_empty() {
            self.fx = None;
            return f.draw_ui();
        }

        let (device, queue, size, key) = (f.device, f.queue, f.size, f.device_key());
        if self.fx.as_ref().is_none_or(|(k, format, _)| *k != key || *format != f.format) {
            let cache = f.pipeline_cache();
            let mut fx = FxRenderer::with_pipeline_cache(device, f.format, FxOptions { dither: true }, cache.as_ref());
            fx.add_format(device, f.ui.layer_format());
            self.fx = Some((key, f.format, fx));
        }
        let Some((_, _, fx)) = &mut self.fx else { return };
        fx.set_srgb_blend(f.srgb_blend());
        fx.prepare_with_encoder(device, queue, f.encoder, &FxFrame { viewport: [size.0, size.1], scale: 1.0, layers: &layers, backdrop: None, sources: &[] }, &slots);
        let clear = f.rt.clear_color();
        f.ui.prepare(device, queue, &mut f.rt.text.atlas, &f.rt.instances, size);
        f.ui.draw_with(f.encoder, f.target, clear, &mut |pass, site| {
            if let Some(k) = at.iter().position(|n| *n == site.index) {
                fx.draw_layer_in(pass, site.format, site.origin, k);
            }
        });
    }
}
