use gpui::{Context, Div, ElementId, Stateful, Window, div, prelude::*, px};

use super::theme;

pub(super) fn icon_button(id: impl Into<ElementId>, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .tooltip(tooltip(label))
        .size(px(26.0))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
}

pub(super) fn tooltip(
    label: &'static str,
) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView {
    move |_, cx| cx.new(|_| Tooltip(label)).into()
}

pub(super) struct Tooltip(pub(super) &'static str);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(5.0))
            .bg(theme::title_bg())
            .border_1()
            .border_color(theme::border_strong())
            .text_xs()
            .text_color(theme::text())
            .whitespace_nowrap()
            .child(self.0)
    }
}
