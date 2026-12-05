//! One line with the title, the indexing status and the disk menu; under it the search box across the width.
use super::theme::{c, DANGER, FG, FG_2, FG_DIM, FG_FAINT, FLOAT, LIFT_2, OK};
use super::AppView;
use crate::logic::format::{format_count, format_size};
use alphadisk_lib::model::{Phase, VolumeStatus};
use gpui::{deferred, div, prelude::*, px, svg, AnyElement, Context, FontWeight};

fn dot(color: u32) -> impl IntoElement {
    div().size(px(7.)).rounded_full().flex_none().bg(c(color))
}

/// «Analizando… 896.109 archivos · 270 GB», «Al día», or what went wrong.
fn status_line(s: &VolumeStatus) -> AnyElement {
    let row = div().flex().items_center().gap(px(7.)).text_color(c(FG_DIM)).text_size(px(12.5)).whitespace_nowrap();
    let stale = |d: gpui::Div| d.when(s.stale, |d| d.child(div().text_color(c(FG_FAINT)).child("puede estar desactualizado")));
    match s.phase {
        Phase::Ready if s.up_to_date => row
            .child(dot(OK))
            .child("Al día")
            .child(div().ml(px(6.)).text_color(c(FG_FAINT)).child(format!("{} archivos", format_count(s.files))))
            .into_any_element(),
        Phase::Ready => row
            .child(dot(FG_FAINT))
            .child("Indexado, sin cambios en vivo")
            .child(div().ml(px(6.)).text_color(c(FG_FAINT)).child(format!("{} archivos", format_count(s.files))))
            .into_any_element(),
        Phase::Error => stale(row.child(dot(DANGER)).child(format!("No se pudo leer {}: {}", s.letter, s.error.clone().unwrap_or_default()))).into_any_element(),
        _ => stale(row.child(format!("Analizando… {} archivos · {}", format_count(s.files), format_size(s.bytes)))).into_any_element(),
    }
}

/// The disk of the header and its menu: the local disks, with their free space or «sin indexar».
fn volume_menu(app: &AppView, cx: &mut Context<AppView>) -> impl IntoElement {
    let letter = app.header_letter().unwrap_or_else(|| "—".into());
    let indexed = app.local_letters();
    let button = div()
        .id("volbtn")
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(8.))
        .py(px(3.))
        .rounded(px(6.))
        .font_weight(FontWeight::SEMIBOLD)
        .when(app.menu_open, |d| d.bg(c(LIFT_2)))
        .hover(|s| s.bg(c(LIFT_2)))
        .child(letter.clone())
        .child(svg().path("chevron.svg").size(px(9.)).text_color(c(FG_DIM)))
        .on_click(cx.listener(|v, _, _, cx| {
            v.menu_open = !v.menu_open;
            cx.notify();
        }));
    let items: Vec<AnyElement> = app
        .infos
        .iter()
        .filter(|v| !v.cloud)
        .map(|v| {
            let is_indexed = indexed.contains(&v.letter);
            let l = v.letter.clone();
            div()
                .id(gpui::SharedString::from(format!("vol-{}", v.letter)))
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(10.))
                .py(px(8.))
                .rounded(px(6.))
                .hover(|s| s.bg(c(0x25252b)))
                .child(div().w(px(14.)).text_size(px(12.)).child(if v.letter == letter { "✓" } else { "" }))
                .child(div().min_w(px(26.)).font_weight(FontWeight::SEMIBOLD).child(v.letter.clone()))
                .child(div().flex_1().text_color(c(FG_2)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(if v.label.is_empty() { "Disco local".to_string() } else { v.label.clone() }))
                .child(div().text_color(c(FG_DIM)).text_size(px(12.)).child(if is_indexed { format!("{} libres", format_size(v.free)) } else { "sin indexar".into() }))
                .when(is_indexed, |d| d.on_click(cx.listener(move |v, _, _, cx| v.pick_disk(l.clone(), cx))))
                .into_any_element()
        })
        .collect();
    div().relative().flex_none().child(button).when(app.menu_open, |d| {
        d.child(deferred(
            div()
                .id("volmenu")
                .occlude()
                .absolute()
                .right(px(0.))
                .top(px(30.))
                .min_w(px(300.))
                .p(px(6.))
                .rounded(px(10.))
                .bg(c(FLOAT))
                .shadow_lg()
                .children(items)
                .on_mouse_down_out(cx.listener(|v, _, _, cx| {
                    v.menu_open = false;
                    cx.notify();
                })),
        ))
    })
}

pub fn render(app: &AppView, cx: &mut Context<AppView>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(12.))
        .pt(px(20.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(24.))
                .min_h(px(28.))
                .child(div().flex_1().text_color(c(FG_DIM)).font_weight(FontWeight::MEDIUM).child("Buscar"))
                .children(app.header_status().map(status_line))
                .child(volume_menu(app, cx)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(42.))
                .px(px(14.))
                .rounded(px(8.))
                // Always focused, like the Tauri app's box: the lighter fill and a line below.
                .bg(c(LIFT_2))
                .border_b_2()
                .border_color(gpui::rgba(0xececef80))
                .child(svg().path("search.svg").size(px(15.)).text_color(c(FG_DIM)))
                .child(app.input.clone()),
        )
        .text_color(c(FG))
}
