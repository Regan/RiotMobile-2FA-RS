use super::TextInput;
use crate::ui::scrollbar::{ScrollbarState, vertical_scrollbar};
use gpui::{
    App, Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, Window,
    WindowOptions, div, point, prelude::*, px,
};
use gpui::{Entity, ScrollDelta, ScrollEvent};

struct List(ScrollbarState, Entity<TextInput>);

impl Render for List {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .child(
                div()
                    .flex()
                    .w(px(210.0))
                    .h(px(200.0))
                    .child(
                        div()
                            .id("list")
                            .w(px(200.0))
                            .h_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.0.handle)
                            .child(div().h(px(800.0))),
                    )
                    .child(vertical_scrollbar("bar", &self.0)),
            )
            .child(div().w(px(325.0)).child(self.1.clone()))
    }
}

// Use real GPUI hit testing and redraws without opening the app or accessing its vault.
#[test]
#[ignore = "requires a Windows desktop with a graphics device"]
fn scrollbar_drag_and_filter_wheel() {
    let (send, receive) = std::sync::mpsc::channel();
    let (changes, queries) = std::sync::mpsc::channel();
    gpui_platform::application().run(move |cx: &mut App| {
        let state = ScrollbarState::new();
        let handle = state.handle.clone();
        let input = cx.new(|cx| {
            TextInput::search("Search accounts…", cx).with_on_change(move |value, _, _| {
                changes.send(value.to_owned()).unwrap();
            })
        });
        let scroll = input.read(cx).scroll.clone();
        let focus = input.read(cx).focus_handle.clone();
        let field = input.clone();
        let open = cx.open_window(
            WindowOptions {
                window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                    point(px(100.0), px(100.0)),
                    gpui::size(px(420.0), px(440.0)),
                ))),
                show: false,
                focus: false,
                ..Default::default()
            },
            move |_, cx| cx.new(|_| List(state, input)),
        );
        cx.spawn(async move |cx| {
            let window = open.await.unwrap();
            cx.update_window(window.into(), |_, window, _| {
                window.resize(gpui::size(px(420.0), px(440.0)));
            })
            .unwrap();
            // Hidden Windows windows get a usable viewport after the first resize.
            for _ in 0..100 {
                if cx
                    .update_window(window.into(), |_, w, _| w.viewport_size().width > px(325.0))
                    .unwrap()
                {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(10))
                    .await;
            }
            cx.update_window(window.into(), |_, window, cx| {
                let draw = |w: &mut Window, cx: &mut App| {
                    w.refresh();
                    w.draw(cx).clear(cx);
                };
                draw(window, cx);
                draw(window, cx);
                let max = handle.max_offset().y;
                let pos = |x, y| point(px(x), px(y));
                let drag = |x, y| {
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: pos(x, y),
                        pressed_button: Some(MouseButton::Left),
                        ..Default::default()
                    })
                };
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: pos(205.0, 45.0),
                        ..Default::default()
                    }),
                    cx,
                );
                window.dispatch_event(drag(35.0, 45.0), cx);
                let sideways = handle.offset().y;
                draw(window, cx);
                window.dispatch_event(drag(35.0, 110.0), cx);
                let down = handle.offset().y;
                draw(window, cx);
                window.dispatch_event(drag(20.0, 80.0), cx);
                let up = handle.offset().y;
                window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: pos(20.0, 80.0),
                        ..Default::default()
                    }),
                    cx,
                );
                window.dispatch_event(drag(205.0, 180.0), cx);
                let released = handle.offset().y;

                window.focus(&focus, cx);
                draw(window, cx);
                let position = scroll.bounds().center();
                let wheel = || {
                    PlatformInput::Scroll(ScrollEvent {
                        position,
                        delta: ScrollDelta::Lines(point(0.0, -3.0)),
                        ..Default::default()
                    })
                };
                window.dispatch_event(wheel(), cx);
                draw(window, cx);
                let placeholder = (scroll.max_offset().x, scroll.offset().x);
                field.update(cx, |input, cx| input.set_value("a".repeat(100), cx));
                draw(window, cx);
                draw(window, cx);
                let caret_offset = scroll.offset().x;
                scroll.set_offset(Default::default());
                window.dispatch_event(wheel(), cx);
                draw(window, cx);
                let filter_x = scroll.offset().x;

                let mut click = |position| {
                    window.dispatch_event(
                        PlatformInput::MouseDown(MouseDownEvent {
                            button: MouseButton::Left,
                            position,
                            click_count: 1,
                            ..Default::default()
                        }),
                        cx,
                    );
                    window.dispatch_event(
                        PlatformInput::MouseUp(MouseUpEvent {
                            button: MouseButton::Left,
                            position,
                            click_count: 1,
                            ..Default::default()
                        }),
                        cx,
                    );
                    draw(window, cx);
                    (focus.is_focused(window), field.read(cx).value().len())
                };
                let outside = click(pos(55.0, 50.0));
                let clear_point = point(scroll.bounds().right() + px(12.0), position.y);
                let cleared = click(clear_point);
                let outside_again = click(pos(55.0, 50.0));
                let inside = click(position);

                // Verify mouse drag selection (drifting vertically below the box) and double-click select-all.
                field.update(cx, |input, cx| input.set_value("Player#NA1", cx));
                draw(window, cx);
                let b = scroll.bounds();
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: point(b.right() - px(4.0), b.center().y),
                        click_count: 1,
                        ..Default::default()
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: point(b.left() - px(10.0), b.bottom() + px(30.0)),
                        pressed_button: Some(MouseButton::Left),
                        ..Default::default()
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: point(b.left() - px(10.0), b.bottom() + px(30.0)),
                        click_count: 1,
                        ..Default::default()
                    }),
                    cx,
                );
                draw(window, cx);
                let dragged_sel = field.read(cx).buffer.selected_text().to_owned();

                // Click once to clear selection, then double-click to highlight everything.
                let click_pos = point(b.left() + px(14.0), b.center().y);
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: click_pos,
                        click_count: 1,
                        ..Default::default()
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: click_pos,
                        click_count: 1,
                        ..Default::default()
                    }),
                    cx,
                );
                draw(window, cx);
                let after_single = field.read(cx).buffer.selected_text().to_owned();
                window.dispatch_event(
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position: click_pos,
                        click_count: 2,
                        ..Default::default()
                    }),
                    cx,
                );
                window.dispatch_event(
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position: click_pos,
                        click_count: 2,
                        ..Default::default()
                    }),
                    cx,
                );
                draw(window, cx);
                let dbl_sel = field.read(cx).buffer.selected_text().to_owned();

                send.send((
                    max,
                    sideways,
                    down,
                    up,
                    released,
                    placeholder,
                    caret_offset,
                    filter_x,
                    [outside, cleared, outside_again, inside],
                    dragged_sel,
                    after_single,
                    dbl_sel,
                ))
                .unwrap();
            })
            .unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    let (
        max,
        sideways,
        down,
        up,
        released,
        placeholder,
        caret_offset,
        filter_x,
        clicks,
        dragged_sel,
        after_single,
        dbl_sel,
    ) = receive.recv().unwrap();
    assert_eq!(max, px(600.0));
    assert_eq!(sideways, px(0.0));
    assert!(down < px(-250.0) && down > px(-280.0), "{down:?}");
    assert!(up > down && up < px(0.0));
    assert_eq!(released, up);
    assert_eq!(placeholder, (px(0.0), px(0.0)));
    assert!(
        caret_offset < px(0.0),
        "long inputs must still follow the caret"
    );
    assert_eq!(filter_x, px(0.0));
    assert_eq!(clicks, [(false, 100), (true, 0), (false, 0), (true, 0)]);
    assert_eq!(dragged_sel, "Player#NA1");
    assert_eq!(after_single, "");
    assert_eq!(dbl_sel, "Player#NA1");
    assert_eq!(queries.try_iter().collect::<Vec<_>>(), [""]);
}
