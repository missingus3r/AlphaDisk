//! The grid of 7 rows (40 to 70 columns by the width) and its legend: the header disk's categories, what is not
//! indexed yet and the free space. A click on a category toggles `tipo:` in the box.
use super::theme::{c, FG, FG_2, FG_DIM};
use super::AppView;
use crate::logic::cats::{category, ANALYZING_COLOR, CATEGORIES, FREE_COLOR};
use crate::logic::cells::{allocate_cells, columns_for, CellKind};
use crate::logic::format::format_size;
use crate::logic::tipo::{has_tipo, toggle_tipo};
use alphadisk_lib::model::Phase;
use gpui::{div, prelude::*, px, AnyElement, Context, Pixels};

const ROWS: usize = 7;
const GAP: f32 = 3.;

/// What the grid shows: the header disk's index.
struct GridData {
    by_cat: Vec<u64>,
    capacity: u64,
    used: u64,
    indexed: u64,
    scanning: bool,
}

fn data(app: &AppView) -> GridData {
    match app.header_status() {
        Some(s) => GridData {
            by_cat: s.by_cat.to_vec(),
            capacity: s.capacity,
            used: s.capacity.saturating_sub(s.free),
            indexed: s.bytes,
            scanning: !matches!(s.phase, Phase::Ready | Phase::Error),
        },
        None => GridData { by_cat: vec![0; CATEGORIES.len()], capacity: 0, used: 0, indexed: 0, scanning: false },
    }
}

fn color_of(k: CellKind) -> u32 {
    match k {
        CellKind::Cat(id) => category(id).color,
        CellKind::Analyzing => ANALYZING_COLOR,
        CellKind::Free => FREE_COLOR,
    }
}

fn label_of(k: CellKind, scanning: bool) -> &'static str {
    match k {
        CellKind::Cat(id) => category(id).label,
        CellKind::Analyzing if scanning => "Analizando…",
        CellKind::Analyzing => "Sin indexar",
        CellKind::Free => "Libre",
    }
}

fn bytes_of(k: CellKind, d: &GridData) -> u64 {
    match k {
        CellKind::Cat(id) => d.by_cat.get(id as usize).copied().unwrap_or(0),
        CellKind::Analyzing => d.used.saturating_sub(d.indexed),
        CellKind::Free => d.capacity.saturating_sub(d.used),
    }
}

/// Toggles `tipo:<cat>` in the box.
fn toggle(app: &mut AppView, id: u8, cx: &mut Context<AppView>) {
    let text = toggle_tipo(&app.query_text(cx), id);
    app.set_query(text, cx);
}

pub fn render(app: &AppView, width: Pixels, cx: &mut Context<AppView>) -> impl IntoElement {
    let d = data(app);
    let w = f32::from(width);
    let cols = columns_for(w);
    // Square cells up to 16 px; wider windows stretch them sideways instead of making the grid taller.
    let cell_w = ((w - GAP * (cols as f32 - 1.)) / cols as f32).max(1.);
    let cell_h = ((w + GAP) / cols as f32 - GAP).clamp(8., 16.);
    let cells = allocate_cells(&d.by_cat, d.capacity, d.used, d.indexed, cols * ROWS, true);
    // Column by column, top to bottom (like `grid-auto-flow: column`).
    let columns: Vec<AnyElement> = cells
        .chunks(ROWS)
        .enumerate()
        .map(|(ci, col)| {
            div()
                .flex()
                .flex_col()
                .gap(px(GAP))
                .children(col.iter().enumerate().map(|(ri, &k)| {
                    let cell = div().id(ci * ROWS + ri).w(px(cell_w)).h(px(cell_h)).rounded(px(2.5)).bg(c(color_of(k)));
                    match k {
                        CellKind::Cat(id) => cell.cursor_pointer().on_click(cx.listener(move |v, _, _, cx| toggle(v, id, cx))).into_any_element(),
                        _ => cell.into_any_element(),
                    }
                }))
                .into_any_element()
        })
        .collect();

    // The legend, in the grid's order: categories from the largest, then what is not indexed, then free.
    let mut kinds: Vec<CellKind> = (0..CATEGORIES.len() as u8).filter(|&i| d.by_cat.get(i as usize).copied().unwrap_or(0) > 0).map(CellKind::Cat).collect();
    kinds.sort_by(|a, b| bytes_of(*b, &d).cmp(&bytes_of(*a, &d)));
    if bytes_of(CellKind::Analyzing, &d) > 0 {
        kinds.push(CellKind::Analyzing);
    }
    kinds.push(CellKind::Free);
    let query = app.query_text(cx);
    let any_active = (0..CATEGORIES.len() as u8).any(|i| has_tipo(&query, i));
    let legend = kinds.into_iter().map(|k| {
        let faded = any_active && !matches!(k, CellKind::Cat(id) if has_tipo(&query, id));
        let item = div()
            .id(gpui::SharedString::from(format!("legend-{k:?}")))
            .flex()
            .items_center()
            .gap(px(7.))
            .py(px(2.))
            .text_size(px(12.))
            .text_color(c(FG_2))
            .when(faded, |d| d.opacity(0.4))
            .child(div().size(px(9.)).rounded(px(2.5)).flex_none().bg(c(color_of(k))))
            .child(label_of(k, d.scanning))
            .child(div().text_color(c(FG_DIM)).child(format_size(bytes_of(k, &d))));
        match k {
            CellKind::Cat(id) => item.cursor_pointer().hover(|s| s.text_color(c(FG))).on_click(cx.listener(move |v, _, _, cx| toggle(v, id, cx))).into_any_element(),
            _ => item.into_any_element(),
        }
    });

    div()
        .flex_none()
        .child(div().mt(px(20.)).flex().gap(px(GAP)).children(columns))
        .child(div().mt(px(14.)).flex().flex_wrap().gap_x(px(20.)).gap_y(px(6.)).children(legend))
}
