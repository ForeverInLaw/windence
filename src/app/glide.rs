use super::*;
use gpui_kit::ScrollHandle;
use std::time::Instant;

/// A row on its way to a new scroll position.
struct Travel {
    from: Pixels,
    to: Pixels,
    started: Instant,
    /// Where the last frame left the row. Anywhere else means the listener
    /// has taken over with the wheel.
    last: Pixels,
}

/// A sideways row that its arrows page through, gliding rather than jumping
/// so the eye can follow which cards went where.
#[derive(Default)]
pub(super) struct GlidingScroll {
    handle: ScrollHandle,
    travel: Option<Travel>,
}

impl GlidingScroll {
    pub(super) fn handle(&self) -> &ScrollHandle {
        &self.handle
    }

    /// Where the row is, or will be once it stops.
    fn destination(&self) -> Pixels {
        self.travel
            .as_ref()
            .map_or(self.handle.offset().x, |travel| travel.to)
    }

    pub(super) fn overflows(&self) -> bool {
        self.handle.max_offset().x > px(0.)
    }

    /// Whether there is anything left to see along `direction` (-1 back, 1
    /// forward).
    pub(super) fn can_page(&self, direction: f32) -> bool {
        // Layout rounds, so an end is an end within half a pixel.
        let slack = px(0.5);
        if direction < 0. {
            self.destination() < -slack
        } else {
            self.destination() > slack - self.handle.max_offset().x
        }
    }

    /// Sends the row one viewport along `direction`, stopping at either end.
    /// Paging again on the way adds to where the row is already heading.
    pub(super) fn page(&mut self, direction: f32, cx: &App) {
        let width = self.handle.bounds().size.width;
        let to =
            (self.destination() - width * direction).clamp(-self.handle.max_offset().x, px(0.));
        if cx.reduce_motion() {
            self.travel = None;
            self.handle.set_offset(point(to, px(0.)));
            return;
        }
        let from = self.handle.offset().x;
        self.travel = Some(Travel {
            from,
            to,
            started: cx.background_executor().now(),
            last: from,
        });
    }

    /// Moves the row to where it belongs in this frame, and reports whether
    /// it needs another one.
    pub(super) fn advance(&mut self, cx: &App) -> bool {
        let Some(travel) = &mut self.travel else {
            return false;
        };
        if self.handle.offset().x != travel.last {
            self.travel = None;
            return false;
        }
        let elapsed = cx.background_executor().now() - travel.started;
        let delta = (elapsed.as_secs_f32() / FAST.as_secs_f32()).min(1.);
        travel.last = travel.from + (travel.to - travel.from) * smooth_out()(delta);
        self.handle.set_offset(point(travel.last, px(0.)));
        if delta == 1. {
            self.travel = None;
        }
        self.travel.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{HeadlessAppContext, NoopTextSystem, size};

    /// Ten 100px cards in a 300px row.
    struct Cards(GlidingScroll);

    impl Render for Cards {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0.advance(cx);
            div()
                .id("cards")
                .w(px(300.))
                .h(px(50.))
                .flex()
                .overflow_x_scroll()
                .track_scroll(self.0.handle())
                .children((0..10).map(|_| div().flex_none().w(px(100.)).h(px(50.))))
        }
    }

    #[test]
    fn paging_glides_adds_up_and_stops_at_the_ends() {
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem));
        let window = cx
            .open_window(size(px(300.), px(50.)), |_, cx| {
                cx.new(|_| Cards(GlidingScroll::default()))
            })
            .expect("cards window");
        let mut frame = |act: &dyn Fn(&mut GlidingScroll, &App)| {
            cx.update_window(window.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .expect("draw");
            cx.update(|cx| window.update(cx, |cards, _, cx| act(&mut cards.0, cx)))
                .expect("cards");
        };
        let offset = |scroll: &GlidingScroll| scroll.handle().offset().x;
        frame(&|_, _| {});
        frame(&|scroll, cx| {
            assert!(!scroll.can_page(-1.), "nothing before the first card");
            assert!(scroll.can_page(1.));
            scroll.page(1., cx);
            assert_eq!(offset(scroll), px(0.), "a click starts the move, no jump");
            scroll.page(1., cx);
            scroll.travel.as_mut().unwrap().started -= FAST;
            scroll.advance(cx);
            assert_eq!(offset(scroll), px(-600.), "two clicks make two pages");
            scroll.page(1., cx);
            assert!(!scroll.can_page(1.), "the last page is where it is heading");
        });
        frame(&|scroll, cx| {
            // The wheel takes the row back mid-glide.
            scroll.handle().set_offset(point(px(-50.), px(0.)));
            assert!(!scroll.advance(cx));
            assert_eq!(offset(scroll), px(-50.));
        });
    }
}
