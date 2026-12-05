//! The window: Buscar over the engine, laid out like the Tauri app (title bar, header, search box, grid, legend,
//! disks, results, shortcut bar).
pub mod icons;
pub mod input;
pub mod theme;

mod disks;
mod footer;
mod grid;
mod header;
mod list;
mod titlebar;

use crate::bridge::Event;
use crate::logic::top::merge_top;
use crate::search::{Action, SearchState, TOP};
use alphadisk_lib::engine::Engine;
use alphadisk_lib::model::{Phase, SortKey, VolumeInfo, VolumeStatus};
use gpui::{actions, div, prelude::*, px, App, Context, Entity, FocusHandle, Focusable, KeyBinding, ScrollStrategy, Task, UniformListScrollHandle, Window};
use input::{InputChanged, TextInput};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use theme::{c, BG, FG, FONT};

actions!(alphadisk, [MoveUp, MoveDown, PageUp, PageDown, Reveal]);

/// The free space of the disks that are not indexed only comes with `volumes()`: read it again this often.
const VOLUMES_EVERY: Duration = Duration::from_secs(60);

pub fn bind_keys(cx: &mut App) {
    input::bind_keys(cx);
    let ctx = Some("AlphaDisk");
    cx.bind_keys([
        KeyBinding::new("up", MoveUp, ctx),
        KeyBinding::new("down", MoveDown, ctx),
        KeyBinding::new("pageup", PageUp, ctx),
        KeyBinding::new("pagedown", PageDown, ctx),
        KeyBinding::new("enter", Reveal, ctx),
    ]);
}

/// Milliseconds since the app started (monotonic): the clock of `SearchState`.
pub fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

pub struct AppView {
    engine: Arc<Engine>,
    infos: Vec<VolumeInfo>,
    statuses: HashMap<String, VolumeStatus>,
    /// The disk the user picked for the header (it counts while it is indexed).
    choice: Option<String>,
    search: SearchState,
    input: Entity<TextInput>,
    scroll: UniformListScrollHandle,
    menu_open: bool,
    home: String,
    _tasks: Vec<Task<()>>,
}

impl AppView {
    pub fn new(engine: Arc<Engine>, events: async_channel::Receiver<Event>, args: &[String], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new("Buscar en todo el disco", cx));
        cx.subscribe(&input, |this: &mut AppView, _, ev: &InputChanged, cx| {
            let a = this.search.on_query(ev.0.clone());
            this.scroll.scroll_to_item(0, ScrollStrategy::Top);
            this.run(a, cx);
            cx.notify();
        })
        .detach();
        window.focus(&input.focus_handle(cx));
        // The engine compacts an index only while the window is unfocused (nobody is looking at its rows).
        cx.observe_window_activation(window, |this, window, _| this.engine.set_focused(window.is_window_active())).detach();

        let mut tasks = Vec::new();
        // Engine events, in order, on the window's thread.
        tasks.push(cx.spawn(async move |this, cx| {
            while let Ok(ev) = events.recv().await {
                if this.update(cx, |v, cx| v.on_event(ev, cx)).is_err() {
                    break;
                }
            }
        }));
        // Volumes and statuses now, and the volumes again every minute.
        tasks.push(cx.spawn(async move |this, cx| loop {
            let Ok(engine) = this.read_with(cx, |v, _| v.engine.clone()) else { break };
            let (infos, status) = cx.background_executor().spawn(async move { (engine.volumes(), engine.status()) }).await;
            if this
                .update(cx, |v, cx| {
                    v.infos = infos;
                    for s in status.volumes {
                        v.statuses.entry(s.letter.clone()).or_insert(s);
                    }
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
            cx.background_executor().timer(VOLUMES_EVERY).await;
        }));

        // Measurement only: type the queries of the file once it exists and a disk is indexed.
        if let Some(path) = alphadisk_lib::elevation::arg_value(args, crate::measure::ARG).map(std::path::PathBuf::from) {
            let args = args.to_vec();
            tasks.push(cx.spawn(async move |this, cx| {
                let queries = loop {
                    cx.background_executor().timer(crate::measure::POLL).await;
                    let ready = this.read_with(cx, |v, _| v.statuses.values().any(|s| s.phase == Phase::Ready)).unwrap_or(false);
                    if let Some(q) = ready.then(|| crate::measure::queries_to_type(&path)).flatten() {
                        break q;
                    }
                };
                for q in queries.into_iter().chain(std::iter::once(String::new())) {
                    if !q.is_empty() {
                        crate::measure::note_typed(&args, &q);
                    }
                    if this.update(cx, |v, cx| v.set_query(q, cx)).is_err() {
                        return;
                    }
                    cx.background_executor().timer(crate::measure::EVERY).await;
                }
            }));
        }

        let mut view = AppView {
            engine,
            infos: Vec::new(),
            statuses: HashMap::new(),
            choice: None,
            search: SearchState::default(),
            input,
            scroll: UniformListScrollHandle::new(),
            menu_open: false,
            home: std::env::var("HOME").unwrap_or_default(),
            _tasks: tasks,
        };
        let first = view.search.on_query(String::new());
        view.run(first, cx);
        view
    }

    /// Indexed volumes that are not cloud drives: the ones the header, grid and legend can show.
    fn local_letters(&self) -> Vec<String> {
        let cloud = |l: &str| self.infos.iter().any(|v| v.cloud && v.letter == l);
        let mut out: Vec<String> = self.statuses.keys().filter(|l| !cloud(l)).cloned().collect();
        out.sort();
        out
    }

    /// The volume of the header: the user's choice while it is indexed, else the first local one.
    fn header_letter(&self) -> Option<String> {
        let locals = self.local_letters();
        self.choice.clone().filter(|c| locals.contains(c)).or_else(|| locals.into_iter().next())
    }

    fn header_status(&self) -> Option<&VolumeStatus> {
        self.statuses.get(&self.header_letter()?)
    }

    fn on_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        let a = match ev {
            Event::Progress(s) => {
                let before = self.statuses.get(&s.letter).map(|o| o.phase);
                let finished = s.phase == Phase::Ready && before != Some(Phase::Ready);
                self.statuses.insert(s.letter.clone(), s);
                // A volume that finished indexing (or appeared) changes the results and the top.
                if finished || before.is_none() {
                    self.search.on_changed(now_ms())
                } else {
                    Action::None
                }
            }
            Event::Changed => self.search.on_changed(now_ms()),
            Event::Reset => self.search.on_reset(now_ms()),
        };
        self.run(a, cx);
        cx.notify();
    }

    /// Carries out what `SearchState` asked for, off the window's thread, and feeds the reply back.
    fn run(&mut self, a: Action, cx: &mut Context<Self>) {
        let engine = self.engine.clone();
        match a {
            Action::None => {}
            Action::Search { seq, q, sort } => cx
                .spawn(async move |this, cx| {
                    let page = cx.background_executor().spawn(async move { engine.search(&q, sort) }).await;
                    let _ = this.update(cx, |v, cx| {
                        let next = v.search.on_result(seq, page, now_ms());
                        v.run(next, cx);
                        cx.notify();
                    });
                })
                .detach(),
            Action::Top { seq } => {
                let letters = self.local_letters();
                cx.spawn(async move |this, cx| {
                    let rows = cx
                        .background_executor()
                        .spawn(async move { merge_top(letters.iter().map(|l| alphadisk_lib::views::top_rows(&engine, l, TOP)).collect(), TOP) })
                        .await;
                    let _ = this.update(cx, |v, cx| {
                        let next = v.search.on_top(seq, rows, now_ms());
                        v.run(next, cx);
                        cx.notify();
                    });
                })
                .detach()
            }
            Action::Later { at_ms } => cx
                .spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(at_ms.saturating_sub(now_ms()))).await;
                    let _ = this.update(cx, |v, cx| {
                        let next = v.search.on_changed(now_ms());
                        v.run(next, cx);
                    });
                })
                .detach(),
        }
    }

    /// Loads the pages rows `from..to` need (the list asks while it scrolls).
    fn need_rows(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        for (gen, p) in self.search.missing_pages(from, to) {
            let engine = self.engine.clone();
            cx.spawn(async move |this, cx| {
                let rows = cx.background_executor().spawn(async move { engine.page(gen, p * crate::search::PAGE, crate::search::PAGE) }).await;
                let _ = this.update(cx, |v, cx| {
                    if v.search.on_page(gen, p, rows) {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    /// Replaces the text of the box (the input emits the change).
    pub fn set_query(&mut self, text: String, cx: &mut Context<Self>) {
        self.input.update(cx, |i, cx| i.set_text(text, cx));
    }

    fn query_text(&self, cx: &App) -> String {
        self.input.read(cx).text().to_string()
    }

    fn set_sort(&mut self, sort: SortKey, cx: &mut Context<Self>) {
        let a = self.search.on_sort(sort);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.run(a, cx);
        cx.notify();
    }

    fn pick_disk(&mut self, letter: String, cx: &mut Context<Self>) {
        self.choice = Some(letter);
        self.menu_open = false;
        cx.notify();
    }

    fn select(&mut self, i: usize, cx: &mut Context<Self>) {
        self.search.selected = i;
        cx.notify();
    }

    fn move_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.search.move_selection(delta);
        self.scroll.scroll_to_item(self.search.selected, ScrollStrategy::Top);
        cx.notify();
    }

    /// ↵: shows the selected row in Files (never elevated), off the window's thread.
    fn reveal(&mut self, _: &Reveal, _: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.search.row(self.search.selected) else { return };
        let path = if r.dir.ends_with('/') || r.dir.is_empty() { format!("{}{}", r.dir, r.name) } else { format!("{}/{}", r.dir, r.name) };
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = alphadisk_lib::shell::reveal_unelevated(&path) {
                    eprintln!("reveal: {e}");
                }
            })
            .detach();
    }
}

impl Focusable for AppView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle.clone()
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = window.viewport_size().width;
        div()
            .key_context("AlphaDisk")
            .on_action(cx.listener(|v, _: &MoveUp, _, cx| v.move_by(-1, cx)))
            .on_action(cx.listener(|v, _: &MoveDown, _, cx| v.move_by(1, cx)))
            .on_action(cx.listener(|v, _: &PageUp, _, cx| v.move_by(-10, cx)))
            .on_action(cx.listener(|v, _: &PageDown, _, cx| v.move_by(10, cx)))
            .on_action(cx.listener(Self::reveal))
            .size_full()
            .flex()
            .flex_col()
            .bg(c(BG))
            .text_color(c(FG))
            .font_family(FONT)
            .text_size(px(13.))
            .line_height(px(18.))
            .child(titlebar::render(cx))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.))
                    .flex()
                    .flex_col()
                    .px(theme::pad())
                    .child(header::render(self, cx))
                    .child(grid::render(self, width - theme::pad() * 2., cx))
                    .child(disks::render(self, cx))
                    .child(list::render(self, cx)),
            )
            .child(footer::render())
    }
}
