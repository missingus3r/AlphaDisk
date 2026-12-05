//! The shortcut bar: the keys that work here, and the version in the corner.
use super::theme::{c, pad, FG_2, FG_DIM, FG_FAINT, LIFT_2};
use gpui::{div, prelude::*, px, FontWeight};

fn shortcut(key: &'static str, label: &'static str) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(7.))
        .child(div().min_w(px(20.)).px(px(6.)).py(px(1.)).rounded(px(4.)).bg(c(LIFT_2)).text_color(c(FG_2)).text_size(px(11.)).font_weight(FontWeight::MEDIUM).flex().justify_center().child(key))
        .child(label)
}

pub fn render() -> impl IntoElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(22.))
        .min_h(px(42.))
        .px(pad())
        .py(px(8.))
        .text_color(c(FG_DIM))
        .text_size(px(12.))
        .child(shortcut("↑↓", "mover"))
        .child(shortcut("↵", "mostrar"))
        .child(div().ml_auto().text_color(c(FG_FAINT)).child(concat!("v", env!("CARGO_PKG_VERSION"), "-gpui")))
}
