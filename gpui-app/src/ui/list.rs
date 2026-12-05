//! The results: a caption (how many, and the order or examples) and a virtual list of 56 px rows, like FileList.tsx.
use super::icons::row_icon;
use super::theme::{c, FG, FG_2, FG_DIM, FG_FAINT, HOVER, LIFT};
use super::AppView;
use crate::logic::cats::category;
use crate::logic::format::{abbreviate_path, format_count, format_relative, format_size};
use alphadisk_lib::model::{EntryRow, SortKey};
use gpui::{div, prelude::*, px, relative, svg, uniform_list, AnyElement, Context, FontWeight, MouseButton};

const ROW_H: f32 = 56.;
/// Rows asked for ahead of the last visible one, so the next page is there before it is needed.
const PREFETCH: usize = 100;
const SORTS: [(SortKey, &str); 5] = [(SortKey::Match, "coincidencia"), (SortKey::Name, "nombre"), (SortKey::Size, "tamaño"), (SortKey::Date, "fecha"), (SortKey::Path, "carpeta")];
const EXAMPLES: [&str; 5] = ["ext:pdf", "tipo:video", ">1gb", "en:Desktop", "fecha:semana"];

fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn row(r: &EntryRow, i: usize, selected: bool, max_alloc: u64, home: &str, now: i64, cx: &mut Context<AppView>) -> AnyElement {
    let cat = category(r.cat);
    let share = if max_alloc > 0 { (r.alloc as f32 / max_alloc as f32).clamp(0.005, 1.) } else { 0. };
    let title = div()
        .flex()
        .items_baseline()
        .gap(px(8.))
        .min_w(px(0.))
        .child(div().font_weight(FontWeight::MEDIUM).overflow_hidden().text_ellipsis().whitespace_nowrap().when(r.deleted, |d| d.line_through()).child(r.name.clone()))
        .child(
            div()
                .flex_none()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(if r.is_dir { FG_FAINT } else { cat.color }))
                .child(if r.is_dir { "Carpeta" } else { cat.tag }),
        )
        .when(r.cloud, |d| d.child(div().flex_none().text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(c(FG_DIM)).child("Drive")));
    div()
        .id(i)
        .w_full()
        .h(px(ROW_H))
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(14.))
        .rounded(px(8.))
        .when(selected, |d| d.bg(c(LIFT)))
        .when(!selected, |d| d.hover(|s| s.bg(c(HOVER))))
        .when(r.deleted, |d| d.opacity(0.45))
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, _, _, cx| v.select(i, cx)))
        .child(div().w(px(30.)).flex_none().flex().justify_center().child(svg().path(row_icon(r.cat, r.is_dir)).size(px(16.)).text_color(c(cat.color))))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .pr(px(28.))
                .child(title)
                .child(div().mt(px(1.)).text_size(px(12.)).text_color(c(FG_DIM)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(abbreviate_path(&r.dir, home)))
                .child(div().mt(px(6.)).h(px(2.)).w(relative(share)).rounded(px(1.)).opacity(0.7).bg(c(cat.color))),
        )
        .child(div().w(px(118.)).flex_none().flex().justify_end().text_size(px(12.)).text_color(c(FG_DIM)).whitespace_nowrap().child(if r.mtime > 0 { format_relative(r.mtime, now) } else { String::new() }))
        .child(div().w(px(88.)).flex_none().flex().justify_end().font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().child(format_size(r.alloc)))
        .into_any_element()
}

/// A row whose page is still on its way.
fn pending(i: usize) -> AnyElement {
    div().id(i).h(px(ROW_H)).into_any_element()
}

/// Plain words: the lead faint, the options dim, the one in use bright and heavy.
fn choice(lead: &'static str, items: Vec<AnyElement>) -> impl IntoElement {
    div().flex().items_baseline().gap(px(11.)).whitespace_nowrap().child(div().text_color(c(FG_FAINT)).child(lead)).children(items)
}

fn caption(app: &AppView, cx: &mut Context<AppView>) -> AnyElement {
    let s = &app.search;
    let head = div().flex_none().flex().items_baseline().gap(px(22.)).min_h(px(24.)).pb(px(6.)).text_size(px(12.)).text_color(c(FG_DIM));
    if s.showing_top() {
        let examples = EXAMPLES
            .iter()
            .map(|ex| {
                let ex = *ex;
                div()
                    .id(ex)
                    .text_color(c(FG_DIM))
                    .hover(|st| st.text_color(c(FG_2)))
                    .child(ex)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        let q = v.query_text(cx);
                        let q = q.trim();
                        v.set_query(if q.is_empty() { ex.to_string() } else { format!("{q} {ex}") }, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        head.child(format!("Los {} archivos más grandes", format_count(s.count() as u64))).child(choice("probá", examples)).into_any_element()
    } else {
        let sorts = SORTS
            .iter()
            .map(|&(key, label)| {
                let active = s.sort == key;
                div()
                    .id(label)
                    .text_color(c(if active { FG } else { FG_DIM }))
                    .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(!active, |d| d.hover(|st| st.text_color(c(FG_2))))
                    .child(label)
                    .on_click(cx.listener(move |v, _, _, cx| v.set_sort(key, cx)))
                    .into_any_element()
            })
            .collect();
        let n = if s.total == 1 { "1 resultado".to_string() } else { format!("{} resultados", format_count(s.total)) };
        head.child(n).child(choice("ordenar por", sorts)).into_any_element()
    }
}

fn empty(title: String, note: Option<&'static str>) -> AnyElement {
    div()
        .pt(px(8.))
        .child(div().text_size(px(15.)).font_weight(FontWeight::MEDIUM).text_color(c(FG_2)).child(title))
        .children(note.map(|n| div().mt(px(6.)).text_color(c(FG_DIM)).child(n)))
        .into_any_element()
}

pub fn render(app: &AppView, cx: &mut Context<AppView>) -> impl IntoElement {
    let s = &app.search;
    let body = div().flex_1().min_h(px(0.)).flex().flex_col().mt(px(26.));
    if s.count() == 0 {
        let q = app.query_text(cx);
        let still_indexing = app.statuses.values().any(|v| v.phase != alphadisk_lib::model::Phase::Ready);
        return match (q.trim().is_empty(), s.settled()) {
            (true, _) => {
                let files: u64 = app.statuses.values().map(|v| v.files).sum();
                body.child(empty(format!("Escribí para buscar en {} archivos", format_count(files)), None))
            }
            (false, true) => body.child(empty(
                format!("Nada coincide con «{}»", q.trim()),
                Some(if still_indexing { "Todavía se está analizando el disco: lo que encuentre aparece cuando termine." } else { "Probá con menos palabras o sin filtros." }),
            )),
            (false, false) => body,
        }
        .into_any_element();
    }
    let count = s.count();
    let list = uniform_list(
        "results",
        count,
        cx.processor(|v: &mut AppView, range: std::ops::Range<usize>, _window, cx| {
            v.need_rows(range.start, (range.end + PREFETCH).min(v.search.count()), cx);
            let max_alloc = v.search.max_alloc();
            let selected = v.search.selected;
            let home = v.home.clone();
            let now = now_unix();
            let rows: Vec<Option<EntryRow>> = range.clone().map(|i| v.search.row(i).cloned()).collect();
            range.zip(rows).map(|(i, r)| match r {
                Some(r) => row(&r, i, i == selected, max_alloc, &home, now, cx),
                None => pending(i),
            }).collect::<Vec<_>>()
        }),
    )
    .track_scroll(app.scroll.clone())
    .flex_1()
    // Like `.list`: rows reach a bit past the content's padding on both sides.
    .ml(px(-14.))
    .mr(super::theme::pad() * -1. + px(6.));
    body.child(caption(app, cx)).child(list).into_any_element()
}
