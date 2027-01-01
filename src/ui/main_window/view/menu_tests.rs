use super::*;
use gpui::{
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, ScrollHandle,
    WindowOptions, point, size,
};
use std::{cell::Cell, rc::Rc, time::Duration};

#[derive(Default)]
struct Cards {
    list: ScrollHandle,
    menu: ScrollHandle,
    open: Option<usize>,
    selected: Rc<Cell<Option<(usize, usize)>>>,
}

impl Render for Cards {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().pt(px(80.0)).child(
            div()
                .id("cards")
                .track_scroll(&self.list)
                .w(px(400.0))
                .h(px(390.0))
                .overflow_y_scroll()
                .children((0..6).map(|row| {
                    let menu = (self.open == Some(row)).then(|| {
                        account_menu_panel(row)
                            .track_scroll(&self.menu)
                            .children((0..6).map(|item| {
                                let selected = self.selected.clone();
                                menu_item(
                                    ("item", item),
                                    "Action",
                                    "Test action",
                                    theme::text(),
                                    move |_, _, _| {
                                        selected.set(Some((row, item)));
                                    },
                                )
                            }))
                    });
                    div()
                        .h(px(130.0))
                        .pt(px(10.0))
                        .pl(px(350.0))
                        .child(account_menu_button(
                            row,
                            cx.listener(move |this, _, _, cx| {
                                this.open = Some(row);
                                cx.notify();
                            }),
                            menu,
                        ))
                })),
        )
    }
}

#[test]
#[ignore = "requires a Windows desktop with a graphics device"]
fn account_menu_flips_at_bottom_and_last_action_is_clickable() {
    let (tx, rx) = std::sync::mpsc::channel();
    let (hint_tx, hints) = std::sync::mpsc::channel();
    gpui_platform::application().run(move |cx| {
        cx.observe_new::<crate::ui::tooltip::Tooltip>(move |tip, _, _| {
            hint_tx.send(tip.0).unwrap();
        })
        .detach();
        let cards = Cards::default();
        let (list, menu, selected) = (
            cards.list.clone(),
            cards.menu.clone(),
            cards.selected.clone(),
        );
        let open = cx.open_window(
            WindowOptions {
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| cx.new(|_| cards),
        );
        cx.spawn(async move |cx| {
            let handle = open.await.unwrap();
            let viewport = size(px(theme::MAIN_WIN_W), px(theme::MAIN_WIN_H));
            cx.update_window(handle.into(), |_, w, _| w.resize(viewport))
                .unwrap();
            for _ in 0..100 {
                cx.background_executor()
                    .timer(Duration::from_millis(10))
                    .await;
                if cx
                    .update_window(handle.into(), |_, w, _| w.viewport_size() == viewport)
                    .unwrap()
                {
                    break;
                }
            }
            let draw = |w: &mut Window, cx: &mut gpui::App| {
                w.refresh();
                w.draw(cx).clear(cx);
            };
            cx.update_window(handle.into(), |_, w, cx| {
                draw(w, cx);
                w.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: point(px(363.0), px(103.0)),
                        ..Default::default()
                    }),
                    cx,
                );
            })
            .unwrap();
            cx.background_executor()
                .timer(Duration::from_millis(650))
                .await;
            cx.update_window(handle.into(), |_, w, cx| {
                let click = |position, w: &mut Window, cx: &mut gpui::App| {
                    w.dispatch_event(
                        PlatformInput::MouseDown(MouseDownEvent {
                            button: MouseButton::Left,
                            position,
                            click_count: 1,
                            ..Default::default()
                        }),
                        cx,
                    );
                    w.dispatch_event(
                        PlatformInput::MouseUp(MouseUpEvent {
                            button: MouseButton::Left,
                            position,
                            click_count: 1,
                            ..Default::default()
                        }),
                        cx,
                    );
                    draw(w, cx);
                };
                draw(w, cx);
                for (offset, y) in [(px(0.0), 90.0), (-list.max_offset().y, 350.0)] {
                    list.set_offset(point(px(0.0), offset));
                    draw(w, cx);
                    click(point(px(363.0), px(y + 13.0)), w, cx);
                    let bounds = menu.bounds();
                    click(point(bounds.center().x, bounds.bottom() - px(16.0)), w, cx);
                    tx.send((bounds, selected.take())).unwrap();
                }
                w.remove_window();
            })
            .unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    let (first, first_action) = rx.recv().unwrap();
    let (last, last_action) = rx.recv().unwrap();
    assert!(
        first.top() >= px(116.0) && first.bottom() <= px(theme::MAIN_WIN_H),
        "{first:?}"
    );
    assert!(
        last.top() >= px(0.0) && last.bottom() <= px(350.0),
        "{last:?}"
    );
    assert_eq!(first_action, Some((0, 5)));
    assert_eq!(last_action, Some((5, 5)));
    assert_eq!(hints.try_recv(), Ok("Account actions"));
}
