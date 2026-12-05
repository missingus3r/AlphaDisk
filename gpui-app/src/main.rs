//! AlphaDisk drawn with GPUI: the Buscar screen over the real engine, to measure against the Tauri app.
mod bridge;
mod logic;
mod search;

use gpui::{div, prelude::*, px, rgb, size, App, Application, Bounds, Context, Window, WindowBounds, WindowOptions};

struct Root;

impl Render for Root {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(rgb(0x0e0e10)).text_color(rgb(0xececef)).p(px(28.)).child("Buscar")
    }
}

fn main() {
    #[cfg(feature = "debug-log")]
    env_logger::init();
    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1200.), px(780.)), cx);
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        cx.open_window(options, |_, cx| cx.new(|_| Root)).expect("open window");
        cx.activate(true);
    });
}
