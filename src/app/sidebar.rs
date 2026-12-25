use super::*;

use super::icons::CadenceIcon;
use gpui_kit::base::{Button, ElementExt as _, Placement, TooltipOverlay, TooltipRequest};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{Bounds, MouseButton, SharedString, TestSupportExt as _};

/// Empty space above the brand row; also the height of the drag strips that
/// surround the Windows traffic lights floating inside it.
const SIDEBAR_TOP_PADDING: f32 = 52.;

/// A pinned playlist's cover. With the gap beside it, names start where the
/// navigation labels above them do.
const PINNED_ART_SIZE: f32 = 24.;

/// The space between a pinned row's cover and its name.
const PINNED_LABEL_GAP: f32 = 8.;

/// How tall a section's heading is with its name showing, counting the space
/// that sets the section apart from the rows above it.
const LIBRARY_HEADING_HEIGHT: f32 = 37.;
const PINNED_HEADING_HEIGHT: f32 = 51.;
/// How tall any heading is on the collapsed rail, where a line stands in for
/// the name.
const COLLAPSED_HEADING_HEIGHT: f32 = 17.;

/// Navigation the sidebar asks the workspace to perform.
pub(super) enum SidebarEvent {
    Navigate(Route),
    Failed(String),
    OpenPlaylist {
        playlist: model::Playlist,
        origin: Route,
    },
}

/// What clicking a library row does. Every row but one navigates; DJ X is
/// a permanent synthetic entry that opens its playlist page.
#[derive(Clone, Copy)]
enum NavTarget {
    Route(Route),
    DjX,
}

/// The library navigation rail.
pub(super) struct Sidebar {
    library: Entity<library::Library>,
    image_cache: Entity<image_cache::BoundedImageCache>,
    brand_mark: Arc<gpui_kit::Image>,
    /// The route to highlight, pushed by the workspace when it navigates.
    route: Route,
    /// Where a pinned playlist should return to when the listener backs out.
    pinned_origin: Route,
    /// The playlist page is showing the DJ lineup, so its row highlights.
    dj_open: bool,
    compact_layout: bool,
    collapsed: bool,
    transition_generation: u64,
    visual_width: Rc<Cell<f32>>,
    transition_from: f32,
    transition_duration: Duration,
    /// Names the collapsed rail's icons and covers beside the rail, where
    /// they do not cover the next one down.
    hints: Entity<TooltipOverlay>,
    /// The row the hint is for. Moving between rows reports the new one
    /// before the old one is left, which must not take the new hint down.
    hinted: Option<ElementId>,
    /// The collapsed rail's row the keyboard is on.
    keyboard_row: Option<ElementId>,
}

impl EventEmitter<SidebarEvent> for Sidebar {}

/// The rail folding or unfolding. Everything inside it moves on this one
/// clock, so rows, names and headings arrive together with the edge.
#[derive(Clone, Copy)]
struct Fold {
    /// How unfolded the rail was when it set off, and will be when it stops:
    /// 0 collapsed, 1 expanded.
    from: f32,
    to: f32,
    duration: Duration,
    /// Tells this move's animations from the last one's.
    generation: u64,
    /// An expanded row's width.
    row_width: f32,
}

impl Fold {
    fn collapsed(self) -> bool {
        self.to == 0.
    }

    fn animate<E: IntoElement + 'static>(
        self,
        element: E,
        id: impl Into<ElementId>,
        frame: impl Fn(E, f32) -> E + 'static,
    ) -> impl IntoElement {
        element.with_animation(
            (id.into(), SharedString::from(self.generation.to_string())),
            Animation::new(self.duration).with_easing(smooth_out()),
            move |element, delta| frame(element, self.from + (self.to - self.from) * delta),
        )
    }

    /// Fades out what only the expanded rail has room for.
    fn fade(self, element: Div, id: impl Into<ElementId>) -> impl IntoElement {
        self.animate(element, id, |element, progress| element.opacity(progress))
    }

    /// Shapes the pill that carries a row's hover and selection: around the
    /// `lead` wide glyph on the collapsed rail, across the row otherwise.
    fn fill(self, fill: Div, id: impl Into<ElementId>, pad: f32, lead: f32) -> impl IntoElement {
        self.animate(
            fill.flex_none()
                .overflow_hidden()
                .flex()
                .items_center()
                .rounded(px(8.)),
            id,
            move |fill, progress| {
                let (width, left, pad) = sidebar_fill_geometry(pad, lead, self.row_width, progress);
                fill.w(px(width)).ml(px(left)).pl(px(pad))
            },
        )
    }

    /// A section's heading: its name, or a short line on the collapsed rail.
    fn heading(
        self,
        palette: CadencePalette,
        label: &'static str,
        height: f32,
    ) -> impl IntoElement {
        let line = div()
            .absolute()
            .top(px(COLLAPSED_HEADING_HEIGHT / 2.))
            .left(px(SIDEBAR_FILL_INSET))
            .w(px(SIDEBAR_FILL_COLLAPSED))
            .h(px(1.))
            .bg(rgb(palette.border));
        let name = components::section_label(palette, label)
            .absolute()
            .left(px(NAV_ROW_PAD))
            .bottom(px(4.));
        // One leaves before the other arrives: they meet in the same place.
        let line = self.animate(line, (label, 0usize), |line, progress| {
            line.opacity((1. - 2. * progress).max(0.))
        });
        let name = self.animate(name, (label, 1usize), |name, progress| {
            name.opacity((2. * progress - 1.).max(0.))
        });
        self.animate(
            div()
                .relative()
                .flex_none()
                .overflow_hidden()
                .child(line)
                .child(name),
            (label, 2usize),
            move |heading, progress| {
                heading.h(px(
                    COLLAPSED_HEADING_HEIGHT + (height - COLLAPSED_HEADING_HEIGHT) * progress
                ))
            },
        )
    }
}

impl Sidebar {
    pub(super) fn new(collapsed: bool, cx: &mut App) -> Self {
        let width = if collapsed {
            COLLAPSED_SIDEBAR_WIDTH
        } else {
            expanded_sidebar_width(false)
        };
        Self {
            library: services::AppServices::library(cx),
            image_cache: services::AppServices::image_cache(cx),
            brand_mark: services::AppServices::brand_mark(cx),
            route: Route::LikedSongs,
            pinned_origin: Route::LikedSongs,
            dj_open: false,
            compact_layout: false,
            collapsed,
            transition_generation: 0,
            visual_width: Rc::new(Cell::new(width)),
            transition_from: width,
            transition_duration: Duration::from_millis(1),
            hints: cx.new(|_| {
                TooltipOverlay::new().render_with(|hint, _, _, _| {
                    div()
                        .id("rail-hint")
                        .test_support()
                        .child(hint)
                        .into_any_element()
                })
            }),
            hinted: None,
            keyboard_row: None,
        }
    }

    pub(super) fn show_route(
        &mut self,
        route: Route,
        pinned_origin: Route,
        dj_open: bool,
        cx: &mut Context<Self>,
    ) {
        if self.route != route || self.pinned_origin != pinned_origin || self.dj_open != dj_open {
            self.route = route;
            self.pinned_origin = pinned_origin;
            self.dj_open = dj_open;
            cx.notify();
        }
    }

    pub(super) fn set_compact_layout(&mut self, compact: bool, cx: &mut Context<Self>) {
        if self.compact_layout != compact {
            self.compact_layout = compact;
            cx.notify();
        }
    }

    /// The width the rail occupies at rest: the collapsed rail while it is
    /// collapsed, the expanded width its tier arms otherwise. The
    /// transition's painted width moves through this on its way, so tiers
    /// keyed on it stay stable while the animation runs.
    pub(super) fn target_width(&self) -> f32 {
        if self.collapsed {
            COLLAPSED_SIDEBAR_WIDTH
        } else {
            expanded_sidebar_width(self.compact_layout)
        }
    }

    pub(super) fn set_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        if self.collapsed == collapsed {
            return;
        }
        let current_width = self.visual_width.get();
        let expanded_width = expanded_sidebar_width(self.compact_layout);
        let target_width = if collapsed {
            COLLAPSED_SIDEBAR_WIDTH
        } else {
            expanded_width
        };
        self.transition_from = current_width;
        self.transition_duration =
            sidebar_transition_duration(current_width, target_width, expanded_width);
        self.collapsed = collapsed;
        self.hints.update(cx, |hints, cx| hints.hide(cx));
        self.keyboard_row = None;
        self.transition_generation = self.transition_generation.wrapping_add(1);
        if let Some(Err(error)) = services::AppServices::set_sidebar_collapsed(collapsed, cx) {
            cx.emit(SidebarEvent::Failed(format!(
                "Could not save sidebar preference: {error}"
            )));
        }
        cx.notify();
    }

    fn show_hint(
        &mut self,
        id: ElementId,
        name: SharedString,
        beside: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hinted = Some(id);
        let request = TooltipRequest::new(beside, move |window, cx| {
            Tooltip::new(name.clone()).build(window, cx)
        })
        .with_placement(Placement::Right);
        self.hints
            .update(cx, |hints, cx| hints.request_show(request, window, cx));
    }

    /// Takes the hint down, unless another row has it by now.
    fn drop_hint(&mut self, id: &ElementId, window: &mut Window, cx: &mut Context<Self>) {
        if self.hinted.as_ref() == Some(id) {
            self.hinted = None;
            self.hints
                .update(cx, |hints, cx| hints.request_hide(window, cx));
        }
    }

    /// The clickable part of a rail row. On the collapsed rail it is only as
    /// wide as the rail, and says its name when the pointer or the keyboard
    /// is on it.
    fn rail_button(
        &self,
        palette: CadencePalette,
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        fold: Fold,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Button {
        let (id, name) = (id.into(), name.into());
        let focus = window
            .use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let button = components::button(palette, id.clone())
            .flex_none()
            .justify_start()
            .track_focus(&focus)
            .aria_label(name.clone());
        if !fold.collapsed() {
            return button.w_full();
        }
        let bounds = Rc::new(Cell::new(Bounds::default()));
        button
            .w(px(COLLAPSED_SIDEBAR_WIDTH - 2. * SIDEBAR_CONTENT_PAD))
            .on_prepaint({
                let (bounds, sidebar) = (bounds.clone(), cx.entity());
                let (id, name) = (id.clone(), name.clone());
                move |at, window, cx| {
                    bounds.set(at);
                    // Follows the focus ring, which a click does not show.
                    let here = focus.is_focused(window) && window.last_input_was_keyboard();
                    if here == (sidebar.read(cx).keyboard_row.as_ref() == Some(&id)) {
                        return;
                    }
                    window.defer(cx, move |window, cx| {
                        sidebar.update(cx, |this, cx| {
                            if here {
                                this.keyboard_row = Some(id.clone());
                                this.show_hint(id, name, at, window, cx);
                            } else {
                                if this.keyboard_row.as_ref() == Some(&id) {
                                    this.keyboard_row = None;
                                }
                                this.drop_hint(&id, window, cx);
                            }
                        });
                    });
                }
            })
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                if *hovered {
                    this.show_hint(id.clone(), name.clone(), bounds.get(), window, cx);
                } else {
                    this.drop_hint(&id, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.hints.update(cx, |hints, cx| hints.hide(cx))),
            )
    }

    /// One row of the pinned section: a playlist that opens its page, or a
    /// folder that opens and closes where it stands, like anywhere else the
    /// library is drawn.
    fn pinned_row(
        &self,
        index: usize,
        row: library_index::LibraryRow,
        origin: Route,
        fold: Fold,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = appearance::Appearance::palette(cx);
        let pad = NAV_ROW_PAD + row.depth() as f32 * 12.;
        let button = self
            .rail_button(
                palette,
                ("pinned-item", index),
                row.label().to_owned(),
                fold,
                window,
                cx,
            )
            .h(px(36.))
            .rounded(px(8.))
            .text_size(px(14.))
            .text_color(rgb(palette.text));
        // The name keeps its width while the rail moves, so it slides under
        // the edge instead of being cut anew in every frame.
        let name = div()
            .flex_none()
            .w(px((fold.row_width
                - pad
                - PINNED_ART_SIZE
                - PINNED_LABEL_GAP
                - NAV_ROW_PAD)
                .max(0.)))
            .truncate()
            .child(row.label().to_owned());
        let fill = |lead: AnyElement| {
            fold.fill(
                div()
                    .h_full()
                    .gap(px(PINNED_LABEL_GAP))
                    .hover(|style| style.bg(rgb(palette.surface_hover)))
                    .child(lead)
                    .child(fold.fade(name, ("pinned-name", index))),
                ("pinned-fill", index),
                pad,
                PINNED_ART_SIZE,
            )
        };
        // Pin order is hand-made, so every row in this section can be
        // picked up and dropped on another to take its place.
        let uri = row.uri();
        let button = components::draggable_pin(
            button,
            palette,
            components::PinDrag::new(
                uri.clone(),
                row.label().to_owned(),
                cx.listener(move |this, dragged: &components::DraggedPin, _, cx| {
                    let dragged = dragged.uri.clone();
                    let target = uri.clone();
                    this.library
                        .update(cx, |library, cx| library.move_pin(&dragged, &target, cx));
                }),
            ),
        );
        match row {
            library_index::LibraryRow::Playlist { playlist, .. } => button
                .child(fill(components::artwork(
                    palette,
                    &self.image_cache,
                    playlist.artwork_url.as_deref(),
                    PINNED_ART_SIZE,
                    components::ARTWORK_RADIUS,
                    CadenceIcon::ListMusic,
                )))
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(SidebarEvent::OpenPlaylist {
                        playlist: playlist.clone(),
                        origin,
                    });
                }))
                .into_any_element(),
            library_index::LibraryRow::Folder { uri, expanded, .. } => button
                .child(fill(
                    div()
                        .w(px(PINNED_ART_SIZE))
                        .flex_none()
                        .flex()
                        .justify_center()
                        .child(components::icon(
                            if expanded {
                                CadenceIcon::FolderOpen
                            } else {
                                CadenceIcon::Folder
                            },
                            16.,
                            palette.text_muted,
                        ))
                        .into_any_element(),
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let uri = uri.clone();
                    this.library
                        .update(cx, |library, cx| library.toggle_pinned_folder(&uri, cx));
                    cx.notify();
                }))
                .into_any_element(),
        }
    }

    fn panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = appearance::Appearance::palette(cx);
        let route = self.route;
        let collapsed = self.collapsed;
        let pinned_origin = self.pinned_origin;
        let expanded_width = expanded_sidebar_width(self.compact_layout);
        let target_width = if collapsed {
            COLLAPSED_SIDEBAR_WIDTH
        } else {
            expanded_width
        };
        let start_width = self.transition_from;
        let animation_duration = self.transition_duration;
        let visual_width = self.visual_width.clone();
        let fold = Fold {
            from: ((start_width - COLLAPSED_SIDEBAR_WIDTH)
                / (expanded_width - COLLAPSED_SIDEBAR_WIDTH))
                .clamp(0., 1.),
            to: if collapsed { 0. } else { 1. },
            duration: animation_duration,
            generation: self.transition_generation,
            row_width: expanded_width - 2. * SIDEBAR_CONTENT_PAD,
        };
        let nav_item = |id: &'static str,
                        label: &'static str,
                        icon: CadenceIcon,
                        selected_icon: CadenceIcon,
                        target: NavTarget,
                        window: &mut Window,
                        cx: &mut Context<Self>| {
            let selected = match target {
                NavTarget::Route(target) => {
                    route == target
                        || (target == Route::Playlists && route == Route::Playlist && !self.dj_open)
                }
                // DJ X shares the playlist page with every other playlist;
                // only its own row lights up when it is the one open.
                NavTarget::DjX => self.dj_open && route == Route::Playlist,
            };
            let fill = fold.fill(
                div()
                    .h_full()
                    .gap(px(12.))
                    .when(selected, |fill| fill.bg(rgb(palette.selected)))
                    .when(!selected, |fill| {
                        fill.hover(|style| style.bg(rgb(palette.surface_hover)))
                    })
                    .child(div().w(px(20.)).flex_none().flex().items_center().child(
                        components::icon(
                            if selected { selected_icon } else { icon },
                            17.,
                            if selected {
                                palette.text_primary
                            } else {
                                palette.text
                            },
                        ),
                    ))
                    .child(fold.fade(div().whitespace_nowrap().child(label), (id, 0usize))),
                (id, 1usize),
                NAV_ROW_PAD,
                NAV_GLYPH_WIDTH,
            );
            self.rail_button(palette, id, label, fold, window, cx)
                .h(px(42.))
                .text_color(rgb(if selected {
                    palette.text_primary
                } else {
                    palette.text
                }))
                .text_size(px(14.))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .child(fill)
                .on_click(cx.listener(move |_, _, _, cx| match target {
                    NavTarget::Route(target) => cx.emit(SidebarEvent::Navigate(target)),
                    NavTarget::DjX => cx.emit(SidebarEvent::OpenPlaylist {
                        playlist: dj::playlist(),
                        origin: pinned_origin,
                    }),
                }))
        };
        let pinned_rows = self.library.read(cx).pinned_rows().clone();
        let pinned: Vec<_> = pinned_rows
            .iter()
            .cloned()
            .enumerate()
            .map(|(index, row)| self.pinned_row(index, row, pinned_origin, fold, window, cx))
            .collect();
        // On the collapsed rail the mark turns into the arrow that opens it.
        let mark = div()
            .relative()
            .flex_none()
            .size(px(BRAND_LOGO_SIZE))
            .child(
                div()
                    .when(collapsed, |mark| {
                        mark.group_hover("sidebar-toggle", |style| style.invisible())
                    })
                    .child(img(self.brand_mark.clone()).size(px(BRAND_LOGO_SIZE))),
            )
            .when(collapsed, |mark| {
                mark.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .invisible()
                        .group_hover("sidebar-toggle", |style| style.visible())
                        .child(components::icon(
                            CadenceIcon::ChevronRight,
                            17.,
                            palette.text_primary,
                        )),
                )
            });
        let brand_fill = fold.fill(
            div()
                .h_full()
                .gap(px(16.5))
                .pr(px(BRAND_ROW_PAD))
                .hover(|style| style.bg(rgb(palette.surface_hover)))
                .child(mark)
                .child(fold.fade(
                    div().whitespace_nowrap().child("Windence"),
                    "sidebar-brand-label",
                ))
                .child(div().flex_1())
                .child(fold.fade(
                    div().flex_none().child(components::icon(
                        CadenceIcon::ChevronLeft,
                        17.,
                        palette.text_primary,
                    )),
                    "sidebar-chevron",
                )),
            "sidebar-brand-fill",
            BRAND_ROW_PAD,
            BRAND_LOGO_SIZE,
        );
        let brand = self
            .rail_button(
                palette,
                "sidebar-toggle",
                if collapsed {
                    "Expand sidebar"
                } else {
                    "Collapse sidebar"
                },
                fold,
                window,
                cx,
            )
            .group("sidebar-toggle")
            .h(px(48.))
            .text_color(rgb(palette.text_primary))
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .child(brand_fill)
            .on_click(cx.listener(|this, _, _, cx| {
                let collapsed = !this.collapsed;
                this.set_collapsed(collapsed, cx);
            }));

        div()
            .w(px(target_width))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .bg(rgb(palette.canvas))
            .border_r_1()
            .border_color(rgb(palette.border))
            .relative()
            .when(cfg!(target_os = "windows"), |sidebar| {
                // Empty padding above the brand row doubles as the drag strip
                // for the custom traffic lights, which float over it from the
                // window root. The strip stops short of the cluster: GPUI
                // resolves overlapping control areas by paint order, and this
                // panel paints before that overlay, so a strip touching the
                // dots would turn their clicks into window drags. Both rects
                // anchor on the panel edges and follow the animated width;
                // below the dot row the full width drags again.
                sidebar
                    .child(window_drag_strip(
                        0.,
                        TRAFFIC_LIGHT_BAND_RIGHT,
                        SIDEBAR_TOP_PADDING,
                    ))
                    .child(window_drag_strip(
                        TRAFFIC_LIGHT_BAND_BOTTOM,
                        0.,
                        SIDEBAR_TOP_PADDING - TRAFFIC_LIGHT_BAND_BOTTOM,
                    ))
            })
            .child(
                div()
                    .w(px(expanded_width))
                    .h_full()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(28.))
                    .p(px(SIDEBAR_CONTENT_PAD))
                    .pt(px(SIDEBAR_TOP_PADDING))
                    .child(brand)
                    .child(
                        // Everything below the brand scrolls together: a long
                        // pinned section used to run off the bottom of the
                        // rail with no way to reach the rest of it.
                        div()
                            .id("sidebar-sections")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(28.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    // Home is Spotify's page, not a library
                                    // item, so it sits above the label.
                                    .child(nav_item(
                                        "nav-home",
                                        "Home",
                                        CadenceIcon::House,
                                        CadenceIcon::House,
                                        NavTarget::Route(Route::Home),
                                        window,
                                        cx,
                                    ))
                                    .child(fold.heading(palette, "Library", LIBRARY_HEADING_HEIGHT))
                                    .child(nav_item(
                                        "nav-library",
                                        "Liked Songs",
                                        CadenceIcon::Heart,
                                        CadenceIcon::HeartFill,
                                        NavTarget::Route(Route::LikedSongs),
                                        window,
                                        cx,
                                    ))
                                    .child(nav_item(
                                        "nav-playlist",
                                        "Playlists",
                                        CadenceIcon::ListMusic,
                                        CadenceIcon::ListMusic,
                                        NavTarget::Route(Route::Playlists),
                                        window,
                                        cx,
                                    ))
                                    .child(nav_item(
                                        "nav-recent",
                                        "Recently played",
                                        CadenceIcon::Clock,
                                        CadenceIcon::Clock,
                                        NavTarget::Route(Route::Recent),
                                        window,
                                        cx,
                                    ))
                                    .child(nav_item(
                                        "nav-dj",
                                        dj::DISPLAY_NAME,
                                        CadenceIcon::Headphones,
                                        CadenceIcon::Headphones,
                                        NavTarget::DjX,
                                        window,
                                        cx,
                                    ))
                                    .when(!pinned.is_empty(), |rows| {
                                        rows.child(fold.heading(
                                            palette,
                                            "Pinned",
                                            PINNED_HEADING_HEIGHT,
                                        ))
                                        .children(pinned)
                                    }),
                            )
                            .child(div().flex_none().h(px(SIDEBAR_CONTENT_PAD))),
                    ),
            )
            .with_animation(
                ("sidebar-width", self.transition_generation as usize),
                Animation::new(animation_duration).with_easing(smooth_out()),
                move |sidebar, delta| {
                    let width = interpolate_sidebar_width(start_width, target_width, delta);
                    visual_width.set(width);
                    sidebar.w(px(width))
                },
            )
    }
}

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .h_full()
            .flex_none()
            .child(self.panel(window, cx))
            // Outside the panel, which cuts off whatever leaves the rail.
            .child(self.hints.clone())
    }
}
