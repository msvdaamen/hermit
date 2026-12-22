//! A dropdown to choose one of several options.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::actions::{SelectDown, SelectUp};
use gpui_kit::base::{
    ElementExt as _, Popup, Scrollbar, Select as BaseSelect, TestSupportExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::styled_scrollbar;
use crate::theme::ActiveTheme;

/// How many options the open list shows; it scrolls when there are more.
const VISIBLE_OPTIONS: u8 = 8;
/// The height of the closed select and of each option, in rems.
const ROW_HEIGHT: f32 = 2.;

type ChangeHandler = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type OpenHandler = Rc<dyn Fn(&mut App)>;

/// Something to choose in a [`Select`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectOption {
    id: SharedString,
    label: SharedString,
}

impl SelectOption {
    /// `id` tells it from the other options of the same select.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
        }
    }
}

/// A dropdown in Hermit's look, as wide as its container. The owner holds
/// the value: the select reports the option it should change to through
/// [`Select::on_change`].
///
/// Up, Down, Enter or Space opens the list. In it, the arrows, Home and End
/// move, Enter or Space chooses, and Escape closes.
#[derive(IntoElement)]
pub struct Select {
    id: SharedString,
    accessibility_label: SharedString,
    options: Vec<SelectOption>,
    selected: SharedString,
    on_change: Option<ChangeHandler>,
}

impl Select {
    /// `accessibility_label` names the setting, usually like the label beside
    /// it.
    pub fn new(id: impl Into<SharedString>, accessibility_label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            accessibility_label: accessibility_label.into(),
            options: Vec::new(),
            selected: SharedString::default(),
            on_change: None,
        }
    }

    pub fn options(mut self, options: impl IntoIterator<Item = SelectOption>) -> Self {
        self.options = options.into_iter().collect();
        self
    }

    /// The id of the option that is chosen now.
    pub fn selected(mut self, id: impl Into<SharedString>) -> Self {
        self.selected = id.into();
        self
    }

    /// Called with the id of an option when the user chooses another one.
    pub fn on_change(
        mut self,
        on_change: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(on_change));
        self
    }
}

/// What a select remembers between frames.
struct SelectState {
    is_open: bool,
    /// The option the keyboard or pointer is on while the list is open. By
    /// id, as the options may change meanwhile.
    highlighted: SharedString,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
    /// The trigger's width, which the list has at least.
    width: Pixels,
    _blur: Subscription,
}

impl SelectState {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        // Tab moves on, and leaves no list behind.
        let blur = cx.on_blur(&focus_handle, window, |this, _, cx| this.close(cx));
        Self {
            is_open: false,
            highlighted: SharedString::default(),
            focus_handle,
            scroll: ScrollHandle::new(),
            width: Pixels::ZERO,
            _blur: blur,
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.is_open {
            self.is_open = false;
            cx.notify();
        }
    }

    /// Moves to the option at `index` and scrolls to it.
    fn highlight(&mut self, options: &[SelectOption], index: usize, cx: &mut Context<Self>) {
        if let Some(option) = options.get(index) {
            self.highlighted = option.id.clone();
            self.scroll.scroll_to_item(index);
            cx.notify();
        }
    }

    fn highlighted_index(&self, options: &[SelectOption]) -> Option<usize> {
        options
            .iter()
            .position(|option| option.id == self.highlighted)
    }
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(SharedString::from(format!("{}-state", self.id)), cx, {
            |window, cx| SelectState::new(window, cx)
        });
        let (is_open, focus_handle) = {
            let state = state.read(cx);
            (state.is_open, state.focus_handle.clone())
        };
        let options: Rc<[SelectOption]> = self.options.into();
        let selected_index = options
            .iter()
            .position(|option| option.id == self.selected)
            .unwrap_or(0);
        let label = options
            .get(selected_index)
            .map(|option| option.label.clone())
            .unwrap_or_default();

        let open: OpenHandler = Rc::new({
            let (state, options) = (state.clone(), options.clone());
            move |cx| {
                state.update(cx, |state, cx| {
                    state.is_open = true;
                    state.highlight(&options, selected_index, cx);
                    cx.notify();
                });
            }
        });
        let choose: ChangeHandler = Rc::new({
            let (state, selected, on_change) = (state.clone(), self.selected, self.on_change);
            move |id, window, cx| {
                state.update(cx, |state, cx| state.close(cx));
                if *id != selected
                    && let Some(on_change) = &on_change
                {
                    on_change(id, window, cx);
                }
            }
        });
        // Moves the highlight from where it is, while the list is open.
        let step = |to: fn(usize, usize) -> usize| {
            let (state, options) = (state.clone(), options.clone());
            move |cx: &mut App| {
                if is_open {
                    state.update(cx, |state, cx| {
                        let index = state.highlighted_index(&options).unwrap_or(selected_index);
                        let last = options.len().saturating_sub(1);
                        state.highlight(&options, to(index, last), cx);
                    });
                }
            }
        };
        let (up, down) = (
            step(|index, _| index.saturating_sub(1)),
            step(|index, last| (index + 1).min(last)),
        );
        let (first, last) = (step(|_, _| 0), step(|_, last| last));

        let trigger = render_trigger(&self.id, label.clone(), &state, open.clone(), window, cx);
        let list = is_open.then(|| {
            render_list(
                &self.id,
                &self.accessibility_label,
                &options,
                selected_index,
                &state,
                choose.clone(),
                cx,
            )
        });

        div()
            .w_full()
            .on_action(move |_: &SelectUp, _, cx| up(cx))
            .on_action(move |_: &SelectDown, _, cx| down(cx))
            .on_key_down(move |event, _, cx| match event.keystroke.key.as_str() {
                "home" => first(cx),
                "end" => last(cx),
                _ => {}
            })
            .child(
                BaseSelect::new(self.id.clone())
                    .open(is_open)
                    .focus_handle(&focus_handle)
                    .accessibility_label(self.accessibility_label)
                    .accessibility_value(label.clone())
                    .on_open_change({
                        let state = state.clone();
                        move |is_open, _, cx| {
                            if is_open {
                                open(cx);
                            } else {
                                state.update(cx, |state, cx| state.close(cx));
                            }
                        }
                    })
                    .on_confirm(move |window, cx| {
                        // The options may have changed since it was highlighted.
                        let index = state.read(cx).highlighted_index(&options);
                        if let Some(option) = options.get(index.unwrap_or(selected_index)) {
                            choose(&option.id, window, cx);
                        }
                    })
                    .child(
                        Popup::new(SharedString::from(format!("{}-popup", self.id)), trigger)
                            .anchor(Anchor::TopRight)
                            .offset(rems(0.25).to_pixels(window.rem_size()))
                            .when_some(list, Popup::content),
                    ),
            )
    }
}

/// The closed select: what is chosen, and a chevron.
fn render_trigger(
    id: &SharedString,
    label: SharedString,
    state: &Entity<SelectState>,
    open: OpenHandler,
    window: &Window,
    cx: &App,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let is_open = state.read(cx).is_open;
    // The select itself takes focus, but this is what shows.
    let shows_focus = is_open
        || state.read(cx).focus_handle.is_focused(window) && window.last_input_was_keyboard();
    let (hover, focus_ring) = (theme.button_hover, theme.focus_ring_around());
    let state = state.clone();
    h_flex()
        .id(SharedString::from(format!("{id}-trigger")))
        .relative()
        .h(rems(ROW_HEIGHT))
        .w_full()
        .gap_2()
        .pl_3()
        .pr_2()
        .rounded(theme.control_radius)
        .bg(theme.button)
        .text_sm()
        .text_color(theme.foreground)
        .hover(move |style| style.bg(hover))
        .when(shows_focus, |trigger| trigger.shadow(focus_ring))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .child(
            div()
                .flex_shrink_0()
                .text_color(theme.muted_foreground)
                .child(IconName::ChevronDown),
        )
        // A press outside the list closes it, and must not open it again.
        .when(!is_open, |trigger| {
            trigger.on_click(move |_, _, cx| open(cx))
        })
        .on_prepaint(move |bounds, _, cx| {
            state.update(cx, |state, _| state.width = bounds.size.width);
        })
}

/// The open list, with the option that is chosen checked.
fn render_list(
    id: &SharedString,
    accessibility_label: &SharedString,
    options: &Rc<[SelectOption]>,
    selected_index: usize,
    state: &Entity<SelectState>,
    choose: ChangeHandler,
    cx: &App,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (item_selected, radius) = (theme.item_selected, theme.item_radius);
    let (highlighted, scroll, width) = {
        let state = state.read(cx);
        let highlighted = state.highlighted_index(options);
        (highlighted, state.scroll.clone(), state.width)
    };
    let closing = state.clone();
    let count = options.len();
    let rows = options.iter().enumerate().map({
        let (state, options) = (state.clone(), options.clone());
        move |(index, option)| {
            let is_highlighted = highlighted == Some(index);
            let (hovered, options) = (state.clone(), options.clone());
            let (chosen, choose) = (option.id.clone(), choose.clone());
            h_flex()
                .id(SharedString::from(format!("{id}-option-{}", option.id)))
                .test_support()
                .role(Role::ListBoxOption)
                .aria_label(option.label.clone())
                .aria_selected(index == selected_index)
                .aria_position_in_set(index + 1)
                .aria_size_of_set(count)
                .when(is_highlighted, |row| {
                    row.bg(item_selected).aria_active_descendant()
                })
                .flex_shrink_0()
                .h(rems(ROW_HEIGHT))
                .px_2()
                .gap_2()
                .rounded(radius)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(option.label.clone()),
                )
                // Kept free on the others, so the labels line up.
                .child(
                    div()
                        .flex_shrink_0()
                        .size_4()
                        .when(index == selected_index, |slot| slot.child(IconName::Check)),
                )
                .on_mouse_move(move |_, _, cx| {
                    hovered.update(cx, |state, cx| {
                        // Without scrolling: the row is under the pointer.
                        if state.highlighted != options[index].id {
                            state.highlighted = options[index].id.clone();
                            cx.notify();
                        }
                    });
                })
                .on_click(move |_, window, cx| choose(&chosen, window, cx))
        }
    });
    div()
        .relative()
        .min_w(width)
        .max_w(rems(20.))
        .rounded(theme.card_radius)
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .text_sm()
        .text_color(theme.foreground)
        .on_mouse_down_out(move |_, _, cx| closing.update(cx, |state, cx| state.close(cx)))
        .child(
            v_flex()
                .id(SharedString::from(format!("{id}-options")))
                .role(Role::ListBox)
                .aria_label(accessibility_label.clone())
                .max_h(rems(ROW_HEIGHT * f32::from(VISIBLE_OPTIONS) + 0.5))
                .p_1()
                .overflow_y_scroll()
                .track_scroll(&scroll)
                .children(rows),
        )
        .when(count > usize::from(VISIBLE_OPTIONS), |list| {
            // Kept clear of the rounded corners, which the thumb would leave.
            list.child(
                div()
                    .absolute()
                    .top_2()
                    .bottom_2()
                    .left_0()
                    .right_0()
                    .child(styled_scrollbar(
                        Scrollbar::vertical(&scroll).viewport_from_layout(),
                        cx,
                    )),
            )
        })
}
