//! The headless harness the UI tests share: an app driven frame by frame, and the shapes and
//! texts it painted.

use std::time::Duration;

use egui::{Event, PointerButton, Pos2, RawInput, Rect, Shape, ViewportId, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::present_tests::id;
use crate::{FigApp, NoServices};

pub(crate) struct Harness {
    pub(crate) ctx: egui::Context,
    pub(crate) app: FigApp,
    time: f64,
}

/// Everything painted, flattened.
pub(crate) fn flat(shapes: &[egui::epaint::ClippedShape]) -> Vec<Shape> {
    fn walk(s: &Shape, out: &mut Vec<Shape>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            other => out.push(other.clone()),
        }
    }
    let mut out = Vec::new();
    for c in shapes {
        walk(&c.shape, &mut out);
    }
    out
}

impl Harness {
    pub(crate) fn new() -> (Self, NodeId) {
        let mut s = Session::new();
        let rect = id(&s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 200, "height": 100})).unwrap());
        s.execute("select.set", &json!({"ids": []})).unwrap();
        let h = Harness { ctx: crate::framework::headless_context(), app: FigApp::new(s, Box::new(NoServices)), time: 0.0 };
        (h, rect)
    }

    /// One frame; the shapes it painted and the repaint delay it asked for.
    pub(crate) fn frame(&mut self, events: Vec<Event>) -> (Vec<Shape>, Duration) {
        self.time += 1.0 / 60.0;
        let input =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(self.time), events, ..Default::default() };
        let app = &mut self.app;
        app.before_input(&self.ctx);
        let mut out = self.ctx.run_ui(input, |ui| app.ui(ui));
        out.textures_delta.clear();
        let delay = out.viewport_output.get(&ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay);
        (flat(&out.shapes), delay)
    }

    /// Let `secs` of UI time pass before the next frame.
    pub(crate) fn skip(&mut self, secs: f64) {
        self.time += secs;
    }

    pub(crate) fn frames(&mut self, n: usize) -> Vec<Shape> {
        let mut last = Vec::new();
        for _ in 0..n {
            last = self.frame(vec![]).0;
        }
        last
    }

    pub(crate) fn click(&mut self, p: Pos2) {
        for pressed in [true, false] {
            self.frame(vec![
                Event::PointerMoved(p),
                Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Default::default() },
            ]);
        }
    }
}

pub(crate) fn texts(shapes: &[Shape]) -> Vec<(String, Pos2, egui::Vec2)> {
    shapes
        .iter()
        .filter_map(|s| match s {
            Shape::Text(t) => Some((t.galley.text().to_string(), t.pos, t.galley.size())),
            _ => None,
        })
        .collect()
}

pub(crate) fn has_text(shapes: &[Shape], s: &str) -> bool {
    texts(shapes).iter().any(|(t, _, _)| t == s)
}

/// The middle of the text `s` on screen.
pub(crate) fn text_center(shapes: &[Shape], s: &str) -> Pos2 {
    let (_, p, size) = texts(shapes).into_iter().find(|(t, _, _)| t == s).unwrap_or_else(|| panic!("no text {s:?}"));
    p + size / 2.0
}
