//! AlphaDisk drawn with GPUI: the Buscar screen over the real engine, to measure against the Tauri app.
mod bridge;
mod logic;
mod measure;
mod search;
mod ui;

use gpui::{px, size, App, AppContext, Application, Bounds, WindowBounds, WindowDecorations, WindowOptions};

fn main() {
    #[cfg(feature = "debug-log")]
    env_logger::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    Application::new().with_assets(ui::icons::Icons).run(move |cx: &mut App| {
        ui::bind_keys(cx);
        let (engine, events) = bridge::start(&args);
        let bounds = Bounds::centered(None, size(px(1200.), px(780.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            window_min_size: Some(size(px(720.), px(480.))),
            app_id: Some("alphadisk-gpui".into()),
            ..Default::default()
        };
        let shutdown = engine.clone();
        cx.open_window(options, |window, cx| cx.new(|cx| ui::AppView::new(engine, events, &args, window, cx))).expect("open window");
        // The window is gone: save the indexes before the process ends (as the Tauri app on ExitRequested).
        cx.on_window_closed(|cx| cx.quit()).detach();
        cx.on_app_quit(move |_| {
            let e = shutdown.clone();
            async move { e.shutdown() }
        })
        .detach();
        cx.activate(true);
    });
}
