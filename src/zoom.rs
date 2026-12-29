//! Magnifies whole outputs around the pointer.
//!
//! The elements of a zoomed output are rendered into an offscreen buffer, which is then drawn
//! enlarged. The pointer is the fixed point of the enlargement, so it shows up exactly where it
//! would without zoom, and pointer and tablet input needs no mapping. Touch does, as it hits what
//! is on the screen. Screenshots and screencasts are not zoomed.

use std::cell::{Cell, RefCell};

use smithay::backend::renderer::element::utils::{CropRenderElement, RescaleRenderElement};
use smithay::backend::renderer::element::RenderElementStates;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::output::Output;
use smithay::utils::{Logical, Point, Rectangle, Scale};

use crate::niri::{Niri, OutputRenderElements};
use crate::render_helpers::offscreen::{OffscreenBuffer, OffscreenRenderElement};
use crate::render_helpers::renderer::NiriRenderer;
use crate::render_helpers::RenderCtx;
use crate::utils::output_size;

pub const MAX_ZOOM: f64 = 10.;
const ZOOM_STEP: f64 = 1.25;
const DEFAULT_ZOOM: f64 = 2.;

/// The zoom level shared by all outputs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zoom {
    factor: f64,
    /// The factor that toggling the zoom returns to.
    toggled: f64,
}

impl Zoom {
    pub fn new(factor: f64) -> Self {
        let mut rv = Self {
            factor: 1.,
            toggled: DEFAULT_ZOOM,
        };
        rv.set(factor);
        rv
    }

    pub fn factor(&self) -> f64 {
        self.factor
    }

    pub fn set(&mut self, factor: f64) {
        // Steps down must arrive at exactly 1, where outputs are rendered normally.
        self.factor = if factor < 1.01 {
            1.
        } else {
            factor.min(MAX_ZOOM)
        };
        if self.factor > 1. {
            self.toggled = self.factor;
        }
    }

    pub fn zoom_in(&mut self) {
        self.set(self.factor * ZOOM_STEP);
    }

    pub fn zoom_out(&mut self) {
        self.set(self.factor / ZOOM_STEP);
    }

    pub fn toggle(&mut self) {
        self.set(if self.factor > 1. { 1. } else { self.toggled });
    }
}

#[derive(Debug, Default)]
pub struct OutputZoom {
    buffer: OffscreenBuffer,
    /// Where the pointer was last seen on this output.
    center: Cell<Option<Point<f64, Logical>>>,
    /// States of the elements in the offscreen buffer, when the last frame was zoomed.
    states: RefCell<Option<RenderElementStates>>,
}

/// What is drawn at `pos` on an output zoomed by `factor` around `center`.
fn unzoom(
    pos: Point<f64, Logical>,
    center: Point<f64, Logical>,
    factor: f64,
) -> Point<f64, Logical> {
    center + (pos - center).downscale(factor)
}

impl Niri {
    /// Renders what the output displays, zoomed if needed.
    pub fn render_to_display<R: NiriRenderer>(
        &self,
        mut ctx: RenderCtx<R>,
        output: &Output,
    ) -> Vec<OutputRenderElements<R>> {
        let zoom = &self.output_state[output].zoom;
        zoom.states.take();

        // Keep track of the pointer even at 1x, so that zooming in starts from the right place.
        self.update_zoom_center(output);

        if self.zoom.factor() > 1. {
            match self.render_zoomed(ctx.as_gles(), output) {
                Ok(elem) => return vec![elem.into()],
                Err(err) => warn!("error rendering zoomed output: {err:?}"),
            }
        }

        self.render_to_vec(ctx, output, true)
    }

    fn render_zoomed(
        &self,
        mut ctx: RenderCtx<GlesRenderer>,
        output: &Output,
    ) -> anyhow::Result<RescaleRenderElement<OffscreenRenderElement>> {
        let _span = tracy_client::span!("Niri::render_zoomed");

        let scale = Scale::from(output.current_scale().fractional_scale());
        let geo = Rectangle::from_size(output_size(output)).to_physical_precise_round(scale);

        let mut elements = Vec::new();
        self.render(ctx.r(), output, true, &mut |elem| {
            elements.extend(CropRenderElement::from_element(elem, scale, geo));
        });

        let zoom = &self.output_state[output].zoom;
        let (elem, _sync, data) = zoom.buffer.render(ctx.renderer, scale, &elements)?;
        zoom.states.replace(Some(data.states));

        let center = self.zoom_center(output).to_physical_precise_round(scale);
        Ok(RescaleRenderElement::from_element(
            elem,
            center,
            self.zoom.factor(),
        ))
    }

    /// The states of the elements in the last frame, if it was zoomed.
    ///
    /// The frame itself then consists of a single element.
    pub fn take_zoomed_states(&self, output: &Output) -> Option<RenderElementStates> {
        self.output_state[output].zoom.states.take()
    }

    fn update_zoom_center(&self, output: &Output) {
        let pointer = self
            .tablet_cursor_location
            .unwrap_or_else(|| self.seat.get_pointer().unwrap().current_location());
        let geo = self.global_space.output_geometry(output).unwrap().to_f64();
        if geo.contains(pointer) {
            self.output_state[output]
                .zoom
                .center
                .set(Some(pointer - geo.loc));
        }
    }

    fn zoom_center(&self, output: &Output) -> Point<f64, Logical> {
        let center = self.output_state[output].zoom.center.get();
        center.unwrap_or_else(|| output_size(output).downscale(2.).to_point())
    }

    /// Converts a global position on the screen to the position of what is drawn there.
    pub fn unzoom(&self, output: &Output, pos: Point<f64, Logical>) -> Point<f64, Logical> {
        let loc = self.global_space.output_geometry(output).unwrap().loc;
        let loc = loc.to_f64();
        unzoom(pos - loc, self.zoom_center(output), self.zoom.factor()) + loc
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stepping_out_ends_at_no_zoom() {
        let mut zoom = Zoom::new(1.);
        for _ in 0..7 {
            zoom.zoom_in();
        }
        for _ in 0..7 {
            assert!(zoom.factor() > 1.);
            zoom.zoom_out();
        }
        assert_eq!(zoom.factor(), 1.);
        zoom.zoom_out();
        assert_eq!(zoom.factor(), 1.);
    }

    #[test]
    fn toggling_returns_to_the_last_zoom() {
        let mut zoom = Zoom::new(1.);
        zoom.toggle();
        assert_eq!(zoom.factor(), DEFAULT_ZOOM);
        zoom.set(3.);
        zoom.toggle();
        assert_eq!(zoom.factor(), 1.);
        zoom.toggle();
        assert_eq!(zoom.factor(), 3.);
    }

    #[test]
    fn touch_hits_what_is_drawn_under_it() {
        let center = Point::new(100., 50.);
        assert_eq!(unzoom(center, center, 4.), center);
        // 40 px on the screen are 10 px of the desktop.
        let pos = Point::new(140., 10.);
        assert_eq!(unzoom(pos, center, 4.), Point::new(110., 40.));
    }
}
