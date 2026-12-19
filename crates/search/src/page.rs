//! A page an item shows in the launcher, in place of the search.

use gpui_kit::{AnyView, App, Entity, EventEmitter, Render, Subscription, Window};

/// What a page asks of the launcher that shows it. The page's view emits it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageEvent {
    /// Show the search the page was opened from again, as Escape does.
    Back,
    /// Close the launcher: the page did what the user came for.
    Close,
}

type Listener = Box<dyn Fn(PageEvent, &mut Window, &mut App)>;
type Subscribe = Box<dyn FnOnce(Listener, &mut Window, &mut App) -> Subscription>;

/// What opening an item shows in the launcher, under the item's title, in
/// place of the search: see [`ItemAction::perform`](crate::ItemAction::perform).
///
/// The page draws itself and handles its own keys, except Escape, which the
/// launcher takes to go back to the search.
pub struct Page {
    view: AnyView,
    subscribe: Subscribe,
}

impl Page {
    /// A page that `view` draws. Give the view keyboard focus before making
    /// the page of it, and keep focus within it for as long as it shows.
    ///
    /// The view asks the launcher to go back or to close by emitting a
    /// [`PageEvent`]. One that never does says so with an empty
    /// `impl EventEmitter<PageEvent>`.
    ///
    /// The launcher hears the view only once it has the page: what the view
    /// emits while it is made, or before
    /// [`perform`](crate::ItemAction::perform) returns, is lost. When there
    /// is no page to show, `perform` returns an error instead.
    pub fn new<V>(view: Entity<V>) -> Self
    where
        V: Render + EventEmitter<PageEvent>,
    {
        let emitter = view.clone();
        Self {
            view: view.into(),
            subscribe: Box::new(move |on_event, window, cx| {
                window.subscribe(&emitter, cx, move |_, event: &PageEvent, window, cx| {
                    on_event(*event, window, cx);
                })
            }),
        }
    }

    /// The view to draw, for whoever shows the page. `on_event` is called
    /// with what the page asks for from now on, in the `window` that shows
    /// it, for as long as the subscription is kept.
    pub fn into_view(
        self,
        window: &mut Window,
        cx: &mut App,
        on_event: impl Fn(PageEvent, &mut Window, &mut App) + 'static,
    ) -> (AnyView, Subscription) {
        let subscription = (self.subscribe)(Box::new(on_event), window, cx);
        (self.view, subscription)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::{
        AppContext as _, Context, Empty, EventEmitter, IntoElement, Render, TestAppContext, Window,
        WindowOptions,
    };

    use super::{Page, PageEvent};

    struct History;

    impl EventEmitter<PageEvent> for History {}

    impl Render for History {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Empty
        }
    }

    #[gpui_kit::test]
    fn whoever_shows_a_page_hears_what_it_asks_for(cx: &mut TestAppContext) {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let (history, subscription) = cx.update(|cx| {
            let history = cx.new(|_| History);
            let window = gpui_kit::open_window(WindowOptions::default(), cx, {
                let history = history.clone();
                |_, _| history
            })
            .expect("open a window")
            .0;
            let asked = asked.clone();
            let (_, subscription) = window
                .update(cx, |_, window, cx| {
                    Page::new(history.clone()).into_view(window, cx, move |event, _, _| {
                        asked.borrow_mut().push(event);
                    })
                })
                .expect("the window is open");
            (history, subscription)
        });

        cx.update(|cx| history.update(cx, |_, cx| cx.emit(PageEvent::Back)));
        cx.run_until_parked();
        assert_eq!(*asked.borrow(), [PageEvent::Back]);

        // No longer shown: what it asks for now reaches no one.
        drop(subscription);
        cx.update(|cx| history.update(cx, |_, cx| cx.emit(PageEvent::Close)));
        cx.run_until_parked();
        assert_eq!(*asked.borrow(), [PageEvent::Back]);
    }
}
