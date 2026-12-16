//! The panel's surface: plain, or with Rune's liquid metal and macOS glass. Metal is drawn in
//! `El::effect` slots by a compositor; it flows while a request waits and holds still otherwise.

use rune::compose::{Compositor, DeviceKey, Frame};
use rune::render::KIND_EFFECT;
use rune::wgpu::TextureFormat;
use rune::{El, SystemMaterial, effect, el};
use rune_fx::{Fx, FxFrame, FxLayer, FxOptions, FxRenderer, FxSlot, LiquidMetalParams, Shape};

use crate::{Bar, ui::Palette};

const RADIUS: f32 = 12.0;
/// Width of the metal edge, pt.
const RIM: f32 = 2.0;
const CHROME: u32 = 1;
const GUNMETAL: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Look {
    #[default]
    Plain,
    /// The plain panel with a gunmetal edge.
    Rim,
    /// macOS glass with a chrome edge.
    Glass,
    /// Gunmetal all over, under a tint that keeps text readable.
    Metal,
}

impl Look {
    /// While we choose one: `WINKTOWER_LOOK=rim|glass|metal`.
    pub fn from_env() -> Self {
        match std::env::var("WINKTOWER_LOOK").as_deref() {
            Ok("rim") => Look::Rim,
            Ok("glass") => Look::Glass,
            Ok("metal") => Look::Metal,
            _ => Look::Plain,
        }
    }
}

fn slot(mark: u32, rim: f32) -> El {
    effect(mark).absolute(0.0, 0.0).w_full().h_full().radius(RADIUS).effect_data([rim, 0.0, 0.0, 0.0])
}

/// Put the panel's content (a full-size column with no fill) on its surface.
pub fn surface(look: Look, p: &Palette, content: El) -> El {
    let root = el().key("surface").w_full().h_full().radius(RADIUS).clip_rounded(RADIUS);
    match look {
        Look::Plain => root.fill(p.bg).border(1.0, p.border).child(content),
        Look::Rim => root.fill(p.bg).child(content).child(slot(GUNMETAL, RIM)),
        Look::Glass => root.system_material(SystemMaterial::Glass).fill(p.bg.alpha(0.55)).child(content).child(slot(CHROME, RIM)),
        Look::Metal => root.child(slot(GUNMETAL, 0.0))
            .child(el().absolute(0.0, 0.0).w_full().h_full().fill(p.bg.alpha(if p.dark { 0.72 } else { 0.8 })))
            .child(content)
            .child(slot(GUNMETAL, RIM)),
    }
}

#[derive(Default)]
pub struct Metal {
    fx: Option<(DeviceKey, TextureFormat, FxRenderer)>,
    /// The metal's own clock, so it resumes where it stopped.
    phase: f64,
    last: f64,
    flowing: bool,
}

impl Compositor<Bar> for Metal {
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
            let mut metal = match f.rt.marks.get(n).copied().unwrap_or(0) {
                CHROME => LiquidMetalParams::chrome(),
                GUNMETAL => LiquidMetalParams::gunmetal(),
                _ => continue,
            };
            let rim = i.uv[0];
            let fill = if rim > 0.0 {
                // Calm and broad: tight ripples break a thin edge into dashes.
                (metal.scale, metal.flow, metal.contrast) = (360.0, 0.25, 0.7);
                Fx::fill(metal.border(rim))
            } else {
                metal.scale = 220.0; // broad ripples behind text
                Fx::fill(metal)
            };
            at.push(n as u32);
            layers.push(fill.on(Shape::rounded(x, y, w, h, RADIUS)).at(self.phase as f32 + 4.0));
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
