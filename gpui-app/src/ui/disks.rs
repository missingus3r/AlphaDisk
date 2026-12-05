//! Under the grid: «Todos» first and then each local disk, all on one line. Each disk is its name, then total,
//! used, free and percent free side by side (each under its label), and a thin bar of what is used.
use super::theme::{c, DANGER, FG, FG_2, FG_DIM, FG_FAINT, OK, TRACK, WARN};
use super::AppView;
use crate::logic::disks::{disk_cards, free_level, free_percent, DiskCard, FreeLevel};
use crate::logic::format::format_size;
use gpui::{div, prelude::*, px, relative, AnyElement, Context, FontWeight};

fn level_color(l: FreeLevel) -> u32 {
    match l {
        FreeLevel::Ok => OK,
        FreeLevel::Warn => WARN,
        FreeLevel::Low => DANGER,
    }
}

const COL_W: f32 = 64.;
const COL_GAP: f32 = 22.;

fn column(caption: &'static str, figure: AnyElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .min_w(px(COL_W))
        .child(div().text_size(px(11.5)).text_color(c(FG_FAINT)).whitespace_nowrap().child(caption))
        .child(figure)
}

fn figure(text: String) -> AnyElement {
    div().text_size(px(22.)).line_height(px(25.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().child(text).into_any_element()
}

fn disk(card: &DiskCard, current: bool, cx: &mut Context<AppView>) -> AnyElement {
    let level = free_level(card.free, card.capacity);
    let used_share = if card.capacity > 0 { (card.used as f32 / card.capacity as f32).min(1.) } else { 0. };
    let name = div()
        .flex()
        .items_baseline()
        .gap(px(7.))
        .mb(px(4.))
        .text_size(px(12.5))
        .text_color(c(FG_DIM))
        .whitespace_nowrap()
        .child(div().font_weight(FontWeight::SEMIBOLD).text_color(c(if current { FG } else { FG_2 })).child(card.letter.clone().unwrap_or_else(|| "Todos".into())))
        .when(card.letter.is_some(), |d| d.child(if card.label.is_empty() { "Disco local".to_string() } else { card.label.clone() }));
    let pct = div()
        .flex()
        .items_center()
        .gap(px(7.))
        .text_color(c(level_color(level)))
        .child(div().size(px(8.)).rounded_full().bg(c(level_color(level))))
        .child(figure(format!("{} %", free_percent(card.free, card.capacity))));
    let body = div()
        .flex()
        .flex_col()
        .child(name)
        .child(
            div()
                .flex()
                .gap(px(COL_GAP))
                .child(column("Total", figure(format_size(card.capacity))))
                .child(column("Usado", figure(format_size(card.used))))
                .child(column("Libre", figure(format_size(card.free))))
                .child(column("% libre", pct.into_any_element())),
        )
        .child(
            div()
                .mt(px(6.))
                .h(px(3.))
                .rounded(px(2.))
                .bg(c(TRACK))
                .overflow_hidden()
                .child(div().h_full().w(relative(used_share)).rounded(px(2.)).bg(c(level_color(level)))),
        );
    match (&card.letter, card.indexed) {
        (Some(l), true) => {
            let l = l.clone();
            div().id(gpui::SharedString::from(format!("disk-{l}"))).cursor_pointer().child(body).on_click(cx.listener(move |v, _, _, cx| v.pick_disk(l.clone(), cx))).into_any_element()
        }
        _ => body.into_any_element(),
    }
}

pub fn render(app: &AppView, cx: &mut Context<AppView>) -> impl IntoElement {
    let current = app.header_letter();
    let cards = disk_cards(&app.infos, &app.statuses);
    div()
        .flex_none()
        .mt(px(20.))
        .flex()
        .flex_wrap()
        .gap_x(px(56.))
        .gap_y(px(14.))
        .children(cards.iter().map(|card| disk(card, card.letter.is_some() && card.letter == current, cx)).collect::<Vec<_>>())
}
