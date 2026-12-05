//! The title bar: the tabs as text (only Buscar works here), a drag zone and the window buttons.
use super::theme::{c, pad, DANGER, FG, FG_2, FG_DIM, LIFT_2};
use super::AppView;
use gpui::{div, prelude::*, px, svg, Context, FontWeight, MouseButton};

const TABS: [&str; 8] = ["Buscar", "Grandes", "Carpetas", "Tipos", "Proyectos", "Limpieza", "Apps", "Mapa"];

fn tab(label: &'static str, active: bool) -> impl IntoElement {
    div()
        .relative()
        .flex()
        .items_center()
        .px(px(10.))
        .text_color(c(if active { FG } else { FG_DIM }))
        .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
        .when(!active, |d| d.hover(|s| s.text_color(c(FG_2))))
        .child(label)
        // The active mark: a short flat bar under the label.
        .when(active, |d| d.child(div().absolute().left(px(10.)).bottom(px(5.)).w(px(14.)).h(px(2.)).rounded(px(1.)).bg(c(FG))))
}

fn win_button(id: &'static str, icon: &'static str, close: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .w(px(46.))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .text_color(c(FG_DIM))
        .hover(move |s| if close { s.bg(c(DANGER)).text_color(c(0xffffff)) } else { s.bg(c(LIFT_2)).text_color(c(FG)) })
        .child(svg().path(icon).size(px(10.)).text_color(c(FG_DIM)))
}

pub fn render(cx: &mut Context<AppView>) -> impl IntoElement {
    let _ = cx;
    div()
        .flex()
        .flex_none()
        .h(px(40.))
        .child(div().flex().pl(pad() - px(10.)).children(TABS.iter().enumerate().map(|(i, t)| tab(t, i == 0))))
        .child(div().flex_1().h_full().on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move()))
        .child(win_button("min", "win/min.svg", false).on_click(|_, window, _| window.minimize_window()))
        .child(win_button("max", "win/max.svg", false).on_click(|_, window, _| window.zoom_window()))
        .child(win_button("close", "win/close.svg", true).on_click(|_, _, cx| cx.quit()))
}
