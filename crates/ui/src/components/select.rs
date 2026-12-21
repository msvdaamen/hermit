//! A choice of one out of a list, which opens below it.

use gpui_kit::assets::IconName;
use gpui_kit::base::actions::{SelectDown, SelectUp};
use gpui_kit::base::{Popup, Select as BaseSelect, TestSupportExt as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::ActiveTheme;

/// The gap between the control and its list. In pixels, as the popup takes it.
const LIST_GAP: Pixels = px(4.);

/// The user chose the option with this id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectEvent(pub SharedString);

/// One of the choices of a [`Select`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectOption {
    id: SharedString,
    label: SharedString,
}

impl SelectOption {
    /// `id` tells the option from the others, and `label` is what shows.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
        }
    }
}

/// A control that shows the chosen option, and lists the others when it is
/// clicked, or opened with Space, Enter or an arrow key. The arrow keys then
/// move through the list, Enter chooses and Escape closes it.
///
/// The owner holds the value: it hears of a choice through [`SelectEvent`],
/// and says what is chosen with [`Select::set_options`].
pub struct Select {
    /// The control's element id; those of its options start with it.
    id: SharedString,
    accessibility_label: SharedString,
    options: Vec<SelectOption>,
    /// The index of the chosen option.
    selected: usize,
    /// The index of the option Enter would choose, while the list is open.
    highlighted: Option<usize>,
    focus_handle: FocusHandle,
    scroll_handle: ScrollHandle,
    _blurred: Subscription,
}

impl EventEmitter<SelectEvent> for Select {}

impl Select {
    /// A select without options yet. It has no visible text besides the chosen
    /// option, so give it an accessibility label that names the setting.
    pub fn new(
        id: impl Into<SharedString>,
        accessibility_label: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle().tab_stop(true);
        let blurred = cx.on_blur(&focus_handle, window, |this, _, cx| this.close(cx));
        Self {
            id: id.into(),
            accessibility_label: accessibility_label.into(),
            options: Vec::new(),
            selected: 0,
            highlighted: None,
            focus_handle,
            scroll_handle: ScrollHandle::new(),
            _blurred: blurred,
        }
    }

    /// Lists `options`, with the one with the id `selected` chosen: the first
    /// when there is none.
    pub fn set_options(
        &mut self,
        options: Vec<SelectOption>,
        selected: &str,
        cx: &mut Context<Self>,
    ) {
        let selected = options
            .iter()
            .position(|option| option.id == selected)
            .unwrap_or(0);
        if self.options != options {
            // An open list stays open, but what was highlighted may be another
            // option now, or none.
            self.highlighted = self
                .highlighted
                .map(|_| selected)
                .filter(|_| !options.is_empty());
        } else if self.selected == selected {
            return;
        }
        self.options = options;
        self.selected = selected;
        cx.notify();
    }

    fn is_open(&self) -> bool {
        self.highlighted.is_some()
    }

    fn open(&mut self, cx: &mut Context<Self>) {
        if !self.options.is_empty() {
            self.highlight(self.selected, cx);
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.highlighted.take().is_some() {
            cx.notify();
        }
    }

    fn highlight(&mut self, index: usize, cx: &mut Context<Self>) {
        self.highlighted = Some(index);
        self.scroll_handle.scroll_to_item(index);
        cx.notify();
    }

    /// Moves the highlight by `step`, up to the ends of an open list.
    fn move_highlight(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(highlighted) = self.highlighted {
            let last = self.options.len().saturating_sub(1);
            self.highlight(highlighted.saturating_add_signed(step).min(last), cx);
        }
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        self.close(cx);
        if index != self.selected
            && let Some(option) = self.options.get(index)
        {
            cx.emit(SelectEvent(option.id.clone()));
        }
    }

    fn render_control(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_open = self.is_open();
        let hover = theme.button_hover;
        let shows_focus = self.focus_handle.is_focused(window) && window.last_input_was_keyboard();
        let label = self.options.get(self.selected).map(|option| &option.label);
        h_flex()
            .id(SharedString::from(format!("{}-control", self.id)))
            .h(rems(2.))
            .w(rems(12.))
            .pl_3()
            .pr_2()
            .gap_2()
            .justify_between()
            .rounded(theme.control_radius)
            .bg(if is_open { hover } else { theme.button })
            .hover(move |style| style.bg(hover))
            .when(shows_focus, |control| {
                control.shadow(theme.focus_ring_around())
            })
            .text_sm()
            .text_color(theme.foreground)
            .child(div().min_w_0().truncate().children(label.cloned()))
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground)
                    .child(IconName::ChevronDown),
            )
            // On the press rather than the click: the same press closes an
            // open list, being outside of it, and must not open it again.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    if this.is_open() {
                        this.close(cx);
                    } else if !is_open {
                        this.open(cx);
                    }
                }),
            )
            .test_support()
    }

    fn render_list(&self, highlighted: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (foreground, item_highlighted, radius) =
            (theme.foreground, theme.item_selected, theme.control_radius);
        div()
            .id(SharedString::from(format!("{}-list", self.id)))
            .role(Role::ListBox)
            .aria_label(self.accessibility_label.clone())
            .track_scroll(&self.scroll_handle)
            .overflow_y_scroll()
            .w(rems(12.))
            .max_h(rems(16.))
            .p_1()
            .rounded(theme.item_radius)
            .bg(theme.popover)
            .border_1()
            .border_color(theme.border)
            .shadow(theme.popover_shadow())
            .text_sm()
            .text_color(foreground)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close(cx)))
            .children(self.options.iter().enumerate().map(|(index, option)| {
                let is_selected = index == self.selected;
                let is_highlighted = index == highlighted;
                h_flex()
                    .id(SharedString::from(format!("{}-{}", self.id, option.id)))
                    .role(Role::ListBoxOption)
                    .aria_label(option.label.clone())
                    .aria_selected(is_selected)
                    .when(is_highlighted, |row| {
                        row.bg(item_highlighted).aria_active_descendant()
                    })
                    .flex_shrink_0()
                    .h(rems(1.75))
                    .px_2()
                    .gap_2()
                    .justify_between()
                    .rounded(radius)
                    .child(div().min_w_0().truncate().child(option.label.clone()))
                    .when(is_selected, |row| {
                        row.child(div().flex_shrink_0().child(IconName::Check))
                    })
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.is_open() && this.highlighted != Some(index) {
                            this.highlighted = Some(index);
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.choose(index, cx)))
                    .test_support()
            }))
    }
}

impl Focusable for Select {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Select {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = self
            .options
            .get(self.selected)
            .map(|option| option.label.clone())
            .unwrap_or_default();
        let popup = Popup::new(
            SharedString::from(format!("{}-popup", self.id)),
            self.render_control(window, cx),
        )
        .anchor(Anchor::TopRight)
        .offset(LIST_GAP);
        let popup = match self.highlighted {
            Some(highlighted) => popup.content(self.render_list(highlighted, cx)),
            None => popup,
        };
        let view = cx.entity().downgrade();
        let confirmed = view.clone();
        div()
            .flex_shrink_0()
            // Before the select below opens the list for the same key: the key
            // that opens it does not move through it.
            .capture_action(cx.listener(|this, _: &SelectUp, _, cx| this.move_highlight(-1, cx)))
            .capture_action(cx.listener(|this, _: &SelectDown, _, cx| this.move_highlight(1, cx)))
            .child(
                BaseSelect::new(self.id.clone())
                    .open(self.is_open())
                    .focus_handle(&self.focus_handle)
                    .accessibility_label(self.accessibility_label.clone())
                    .accessibility_value(label)
                    .on_open_change(move |open, _, cx| {
                        view.update(
                            cx,
                            |this, cx| {
                                if open { this.open(cx) } else { this.close(cx) }
                            },
                        )
                        .ok();
                    })
                    .on_confirm(move |_, cx| {
                        confirmed
                            .update(cx, |this, cx| {
                                if let Some(highlighted) = this.highlighted {
                                    this.choose(highlighted, cx);
                                }
                            })
                            .ok();
                    })
                    .child(popup),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyWindowHandle, AppContext as _, Entity, Focusable as _, TestAppContext, WindowOptions,
    };

    use super::{Select, SelectEvent, SelectOption};

    /// Opens a select of three fruits with the second chosen, focused, and
    /// returns it with what is chosen from then on.
    fn open(
        cx: &mut TestAppContext,
    ) -> (AnyWindowHandle, Entity<Select>, Rc<RefCell<Vec<String>>>) {
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let (handle, select) = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let mut select = Select::new("fruit", "Fruit", window, cx);
                    let options = ["apple", "banana", "cherry"].map(|id| SelectOption::new(id, id));
                    select.set_options(options.into(), "banana", cx);
                    window.focus(&select.focus_handle(cx), cx);
                    select
                })
            })
            .expect("open a window")
        });
        cx.update(|cx| {
            let chosen = chosen.clone();
            cx.subscribe(&select, move |_, SelectEvent(id), _| {
                chosen.borrow_mut().push(id.to_string());
            })
            .detach();
        });
        (handle, select, chosen)
    }

    fn act(
        cx: &mut TestAppContext,
        handle: AnyWindowHandle,
        action: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App),
    ) {
        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
            action(window, cx);
        })
        .unwrap();
        cx.run_until_parked();
        // Twice: the list is placed once its control has been.
        for _ in 0..2 {
            cx.update_window(handle, |_, window, cx| window.render_frame(cx))
                .unwrap();
        }
    }

    fn is_open(cx: &mut TestAppContext, handle: AnyWindowHandle) -> bool {
        cx.update_window(handle, |_, window, _| {
            window.try_find("fruit-apple").is_some()
        })
        .unwrap()
    }

    #[gpui_kit::test]
    fn the_keyboard_opens_moves_and_chooses(cx: &mut TestAppContext) {
        let (handle, _, chosen) = open(cx);
        assert!(!is_open(cx, handle));

        // Opens on the chosen one, and stops at the last.
        for key in ["down", "down", "down"] {
            act(cx, handle, |window, cx| window.press(key, cx));
            assert!(is_open(cx, handle));
        }
        act(cx, handle, |window, cx| window.press("enter", cx));
        assert!(!is_open(cx, handle));
        assert_eq!(*chosen.borrow(), ["cherry"]);

        for key in ["space", "up", "enter"] {
            act(cx, handle, |window, cx| window.press(key, cx));
        }
        assert_eq!(*chosen.borrow(), ["cherry", "apple"]);
    }

    #[gpui_kit::test]
    fn escape_and_the_same_choice_change_nothing(cx: &mut TestAppContext) {
        let (handle, _, chosen) = open(cx);
        for key in ["down", "up", "escape"] {
            act(cx, handle, |window, cx| window.press(key, cx));
        }
        assert!(!is_open(cx, handle));
        for key in ["enter", "enter"] {
            act(cx, handle, |window, cx| window.press(key, cx));
        }
        assert!(!is_open(cx, handle));
        assert!(chosen.borrow().is_empty());
    }

    #[gpui_kit::test]
    fn a_click_opens_closes_and_chooses(cx: &mut TestAppContext) {
        let (handle, _, chosen) = open(cx);
        act(cx, handle, |window, cx| window.click("fruit-control", cx));
        assert!(is_open(cx, handle));
        act(cx, handle, |window, cx| window.click("fruit-control", cx));
        assert!(!is_open(cx, handle));

        act(cx, handle, |window, cx| window.click("fruit-control", cx));
        act(cx, handle, |window, cx| window.click("fruit-apple", cx));
        assert!(!is_open(cx, handle));
        assert_eq!(*chosen.borrow(), ["apple"]);
    }

    #[gpui_kit::test]
    fn new_options_show_in_an_open_list_with_the_first_for_an_unknown_choice(
        cx: &mut TestAppContext,
    ) {
        let (handle, select, _) = open(cx);
        act(cx, handle, |window, cx| window.press("down", cx));
        select.update(cx, |select, cx| {
            let options = vec![
                SelectOption::new("date", "date"),
                SelectOption::new("fig", "fig"),
            ];
            select.set_options(options, "banana", cx);
            assert_eq!(select.selected, 0);
        });
        // The list, already open, shows the new options.
        act(cx, handle, |_, _| {});
        cx.update_window(handle, |_, window, _| {
            assert_eq!(window.find("fruit-date").selected(), Some(true));
            assert_eq!(window.find("fruit-fig").selected(), Some(false));
        })
        .unwrap();
    }
}
