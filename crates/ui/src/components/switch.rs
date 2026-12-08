//! A switch for a setting that takes effect at once.

use std::rc::Rc;

use gpui_kit::base::{Switch as BaseSwitch, SwitchThumb, SwitchTrack};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::ActiveTheme;

type ChangeHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// An on/off switch in Hermit's look. The owner holds the value: the switch
/// reports the value it should change to through [`Switch::on_change`].
///
/// It has no visible text, so give it an accessibility label that names the
/// setting, usually the same as the label beside it.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    checked: bool,
    accessibility_label: SharedString,
    on_change: Option<ChangeHandler>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, accessibility_label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            checked: false,
            accessibility_label: accessibility_label.into(),
            on_change: None,
        }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn on_change(mut self, on_change: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(on_change));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let checked = self.checked;
        let focus_ring = theme.focus_ring_around();
        let (track, thumb) = if checked {
            (theme.switch_track_checked, theme.switch_thumb_checked)
        } else {
            (theme.switch_track, theme.switch_thumb)
        };

        BaseSwitch::new(self.id.clone())
            .checked(checked)
            .accessibility_label(self.accessibility_label)
            .when_some(self.on_change, |switch, on_change| {
                switch.on_change(move |checked, _, window, cx| on_change(checked, window, cx))
            })
            .flex_shrink_0()
            .rounded_full()
            .focus_visible(move |style| style.shadow(focus_ring))
            .child(
                // The thumb sits at the end the value names; it does not slide.
                SwitchTrack::new((self.id, "track"))
                    .checked(checked)
                    .flex()
                    .items_center()
                    .when(checked, |track| track.justify_end())
                    .w(rems(2.25))
                    .h(rems(1.25))
                    .p(rems(0.125))
                    .rounded_full()
                    .bg(track)
                    .child(
                        SwitchThumb::new(checked)
                            .size(rems(1.))
                            .rounded_full()
                            .bg(thumb),
                    ),
            )
    }
}
