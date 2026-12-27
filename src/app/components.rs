use super::*;

use super::icons::CadenceIcon;
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::Button;
use gpui_kit::component::{IconNamed as _, tooltip::Tooltip};

/// Shared building blocks for Cadence views.
///
/// These are free functions rather than methods so that every view entity can
/// reach them, and they take the palette by value so a view always draws with
/// the appearance resolved for the frame it is rendering.
/// The heart's hit area, which the track list also sizes its column to.
pub(super) const LIKED_HEART_SIZE: f32 = 36.;

/// How thick the progress and volume sliders are drawn.
pub(super) const SLIDER_TRACK_HEIGHT: f32 = 4.;

/// The space on both sides of a page's contents.
pub(super) const PAGE_PADDING: f32 = 32.;

/// Focused controls handle Space through their own click action.
pub(super) const CONTROL_KEY_CONTEXT: &str = "Control";

pub(super) fn button(palette: CadencePalette, id: impl Into<ElementId>) -> Button {
    Button::new(id)
        .key_context(CONTROL_KEY_CONTEXT)
        .line_height(gpui_kit::phi())
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        // Every control answers the press itself, not only the release.
        .active(|style| style.opacity(0.7))
        .focus_visible(|style| style.shadow(inset_focus_ring(palette.focus_ring)))
}

/// Names an icon-only control for the pointer, as its accessible name does
/// for a screen reader.
fn hint(button: Button, label: SharedString) -> Button {
    button
        .aria_label(label.clone())
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
}

/// Filled primary controls use their foreground so the inner stroke clears the fill.
pub(super) fn filled_button(palette: CadencePalette, id: impl Into<ElementId>) -> Button {
    button(palette, id).focus_visible(|style| style.shadow(inset_focus_ring(palette.on_accent)))
}

/// A thin inner stroke keeps focus visible inside clipped rows without moving content.
pub(super) fn inset_focus_ring(color: u32) -> Vec<gpui_kit::BoxShadow> {
    vec![
        gpui_kit::BoxShadow::new(px(0.), px(0.), rgb(color).into())
            .spread_radius(px(1.))
            .inset(),
    ]
}

/// Text fields show their active editor for pointer and keyboard focus alike.
pub(super) fn text_field_frame(
    palette: CadencePalette,
    input: &Entity<InputState>,
    window: &Window,
    cx: &App,
) -> Div {
    let focused = input.read(cx).focus_handle(cx).is_focused(window);
    div()
        .flex()
        .items_center()
        .px(tokens::FIELD_INSET)
        .rounded(tokens::FIELD_RADIUS)
        .border_1()
        .border_color(rgb(if focused {
            palette.focus_ring
        } else {
            palette.border
        }))
        .bg(rgb(palette.surface))
}

/// The field that narrows the list on a page: a magnifier and a text input
/// that empties with its clear button. The caller sizes and places it.
pub(super) fn search_field(
    palette: CadencePalette,
    input: &Entity<InputState>,
    input_id: &'static str,
    label: &'static str,
    window: &Window,
    cx: &App,
) -> Div {
    text_field_frame(palette, input, window, cx)
        .min_w_0()
        .h(tokens::CONTROL_SIZE)
        .flex_none()
        .child(icon(CadenceIcon::Search, 16., palette.text_muted))
        .child(
            Input::new(input)
                .id(input_id)
                .aria_label(label)
                .appearance(false)
                .bordered(false)
                .focus_bordered(false)
                .cleanable(true)
                .flex_1()
                .min_w_0()
                .h_full(),
        )
}

/// The element ids and wording that tell one [`HeadingSearch`] from another.
#[derive(Clone, Copy)]
pub(super) struct HeadingSearchSpec {
    pub(super) input: &'static str,
    /// The magnifier an idle field folds into on a narrow page.
    pub(super) open: &'static str,
    /// The placeholder and accessible name of the field.
    pub(super) label: &'static str,
}

/// The local search of a page that opens with a plain heading.
///
/// A wide page keeps the field in the heading. A narrow one has no room
/// there: it shows a magnifier, and the open field takes its own row under
/// the heading. The page subscribes to `input` and does the filtering.
pub(super) struct HeadingSearch {
    input: Entity<InputState>,
    spec: HeadingSearchSpec,
}

/// Where the search is drawn this frame: in the heading or in the row under
/// it.
pub(super) struct HeadingSearchSlots {
    pub(super) heading: Option<AnyElement>,
    pub(super) row: Option<AnyElement>,
}

impl HeadingSearch {
    pub(super) fn new(spec: HeadingSearchSpec, window: &mut Window, cx: &mut App) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(spec.label)
                .clean_on_escape()
        });
        Self { input, spec }
    }

    pub(super) fn input(&self) -> &Entity<InputState> {
        &self.input
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.input.read(cx).focus_handle(cx), cx);
    }

    /// Empties the field. The page drops its own filter alongside, because
    /// a value set from code reports no change.
    pub(super) fn clear(&self, window: &mut Window, cx: &mut App) {
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// Lays the search out for a page whose content is `content_width` wide.
    pub(super) fn slots(
        &self,
        palette: CadencePalette,
        content_width: f32,
        window: &Window,
        cx: &App,
    ) -> HeadingSearchSlots {
        let field = || {
            search_field(
                palette,
                &self.input,
                self.spec.input,
                self.spec.label,
                window,
                cx,
            )
        };
        if !uses_compact_content_layout(content_width) {
            return HeadingSearchSlots {
                heading: Some(field().w(px(260.)).into_any_element()),
                row: None,
            };
        }
        let input = self.input.read(cx);
        let focus_handle = input.focus_handle(cx);
        if !input.value().is_empty() || focus_handle.is_focused(window) {
            return HeadingSearchSlots {
                heading: None,
                row: Some(
                    field()
                        .w_full()
                        .max_w(px(400.))
                        .mb(px(16.))
                        .into_any_element(),
                ),
            };
        }
        HeadingSearchSlots {
            heading: Some(
                icon_button(
                    palette,
                    self.spec.open,
                    CadenceIcon::Search,
                    self.spec.label,
                )
                .on_click(move |_, window, cx| window.focus(&focus_handle, cx))
                .into_any_element(),
            ),
            row: None,
        }
    }
}

/// A pinned row on its way to a new place in the section.
///
/// The payload carries the pin being dragged; the row it is dropped on says
/// where it lands. This is also the element drawn under the pointer, which
/// is why it renders itself.
#[derive(Clone)]
pub(super) struct DraggedPin {
    pub(super) uri: String,
    pub(super) label: SharedString,
}

impl Render for DraggedPin {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = appearance::Appearance::palette(cx);
        div()
            .px(px(10.))
            .py(px(6.))
            .rounded(px(8.))
            .bg(rgb(palette.control))
            .text_size(px(14.))
            .text_color(rgb(palette.text))
            .child(self.label.clone())
    }
}

/// The callback a dropped pin triggers: where the pin landed, on the window
/// and app that drew the rows.
type OnPinDrop = Box<dyn Fn(&DraggedPin, &mut Window, &mut App)>;

/// What one row of the pinned section needs to join the drag: the pin it
/// draws, and what to do when another pin is dropped on it.
pub(super) struct PinDrag {
    pub(super) pin: DraggedPin,
    pub(super) on_drop: OnPinDrop,
}

impl PinDrag {
    pub(super) fn new(
        uri: String,
        label: impl Into<SharedString>,
        on_drop: impl Fn(&DraggedPin, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            pin: DraggedPin {
                uri,
                label: label.into(),
            },
            on_drop: Box::new(on_drop),
        }
    }
}

/// Makes a row of the pinned section both draggable and a place to drop
/// another one.
pub(super) fn draggable_pin(row: Button, palette: CadencePalette, drag: PinDrag) -> Button {
    row.on_drag(drag.pin, |dragged, _, _, cx| {
        let dragged = dragged.clone();
        cx.new(|_| dragged)
    })
    .drag_over::<DraggedPin>(move |style, _, _, _| style.bg(rgb(palette.selection)))
    .on_drop(drag.on_drop)
}

/// The transient banner for things that finished without a page to say so.
/// A failure carries an alert icon and stays until dismissed; a confirmation
/// goes away on its own.
///
/// `action` is a button for what the listener can do about it.
///
/// The arrival is a drop and fade: the banner starts `EDGE_DISTANCE` above
/// its place, transparent, and comes down on `MEDIUM`. `generation` keys the
/// animation, so a notice replacing the one on screen starts its own
/// entrance instead of inheriting the replaced one's progress. There is no
/// exit animation: the banner unmounts the moment its state clears, which
/// is what keeps the dismiss timer exact (see `Notice`).
pub(super) fn action_notice_banner(
    palette: CadencePalette,
    message: String,
    severity: Option<NoticeSeverity>,
    generation: usize,
    action: Option<Button>,
    on_dismiss: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let failure = severity == Some(NoticeSeverity::Failure);
    deferred(
        div()
            .id("action-notice")
            .occlude()
            .absolute()
            .top(px(76.))
            .right(px(24.))
            .w(px(360.))
            .min_h(px(48.))
            .px(px(14.))
            .py(px(8.))
            .rounded(tokens::CONTAINER_RADIUS)
            .border_1()
            .border_color(rgb(palette.border))
            .bg(rgb(palette.surface_raised))
            .shadow_lg()
            .flex()
            .items_center()
            .gap(px(10.))
            .text_size(tokens::BODY_TEXT)
            .text_color(rgb(palette.text_primary))
            .test_support()
            .aria_label(message.clone())
            .when(failure, |banner| {
                banner.child(icon(CadenceIcon::CircleAlert, 18., palette.danger).flex_shrink_0())
            })
            .child(div().flex_1().min_w_0().child(message))
            .children(action.map(|action| action.flex_shrink_0()))
            .child(
                icon_button(
                    palette,
                    "dismiss-action-notice",
                    CadenceIcon::Close,
                    "Dismiss",
                )
                .size(px(32.))
                .flex_shrink_0()
                .on_click(on_dismiss),
            )
            .with_animation(
                animation_id("action-notice-arrival", generation),
                Animation::new(MEDIUM).with_easing(smooth_out()),
                move |banner, delta| {
                    banner
                        .top(px(76. - EDGE_DISTANCE * (1. - delta)))
                        .opacity(delta)
                },
            ),
    )
    .into_any_element()
}

/// The icon every view draws with: a bundle glyph resolved through the
/// app's asset source.
pub(super) fn icon(name: CadenceIcon, size: f32, color: u32) -> gpui_kit::component::Icon {
    gpui_kit::component::Icon::empty()
        .path(name.path())
        .with_size(px(size))
        .text_color(rgb(color))
}

/// The height of a pill, which is how far anything anchored under one has
/// to drop to clear it.
pub(super) const PILL_HEIGHT: f32 = 40.;

pub(super) fn pill(
    palette: CadencePalette,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
) -> Button {
    let (background, foreground) = if primary {
        (rgb(palette.text_primary), rgb(palette.surface))
    } else {
        (rgb(palette.control), rgb(palette.text_primary))
    };
    let button = if primary {
        filled_button(palette, id)
    } else {
        button(palette, id)
    };
    button
        .h(px(PILL_HEIGHT))
        .px(px(16.))
        .rounded(px(40.))
        .bg(background)
        .text_color(foreground)
        .text_size(tokens::PILL_TEXT)
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .hover(move |style| {
            style.bg(if primary {
                rgb(palette.accent_hover)
            } else {
                rgb(palette.control_hover)
            })
        })
        .child(label.into())
}

/// A link that reads like the copy around it until the pointer or keyboard
/// focus reaches it, so a line of credits stays quiet at rest.
///
/// Built on the base button with the link role because gpui-kit 0.7 cannot
/// observe its base link in tests. The button's neutral line height is set
/// back to the window's so the text keeps its metrics.
pub(super) fn link(
    palette: CadencePalette,
    id: impl Into<ElementId>,
    window: &Window,
) -> gpui_kit::base::Button {
    gpui_kit::base::Button::new(id)
        .key_context(CONTROL_KEY_CONTEXT)
        .role(gpui_kit::Role::Link)
        .line_height(window.text_style().line_height)
        .cursor_pointer()
        .hover(|style| style.underline().text_color(rgb(palette.text_primary)))
        .focus_visible(|style| style.underline().text_color(rgb(palette.text_primary)))
}

/// Opens the page behind a credited name.
pub(super) type OpenPage = Rc<dyn Fn(&page::PageEvent, &mut Window, &mut App)>;

/// Makes `link` open `target`, without also clicking the row it may sit in.
pub(super) fn page_link(link: Button, target: page::PageEvent, open: &OpenPage) -> Button {
    let open = open.clone();
    link.on_click(move |_, window, cx| {
        cx.stop_propagation();
        open(&target, window, cx);
    })
}

/// Who a track credits on one line, each artist Spotify has a page for a
/// link built by `link`. A track stored with only its joined artist names
/// credits that whole line as plain text.
pub(super) fn artist_credits(
    track: Option<&model::Track>,
    link: impl Fn(usize) -> Button,
    open: OpenPage,
) -> Div {
    let name = |name: &str| {
        div()
            .min_w_0()
            .truncate()
            .child(SharedString::from(name.to_owned()))
    };
    let line = div().flex().min_w_0();
    let Some(track) = track else {
        return line.child(name(""));
    };
    if track.artists.is_empty() {
        return line.child(name(&track.artist));
    }
    track
        .artists
        .iter()
        .enumerate()
        .fold(line, |line, (index, artist)| {
            line.when(index > 0, |line| line.child(div().flex_none().child(", ")))
                .child(if artist.source_id.is_some() {
                    let target = page::PageEvent::OpenArtist(artist.clone());
                    page_link(link(index), target, &open)
                        .min_w_0()
                        .child(name(&artist.name))
                        .into_any_element()
                } else {
                    name(&artist.name).into_any_element()
                })
        })
}

/// An icon-only button. The caller names the action in human words: an
/// icon alone says nothing to a screen reader, so a call without a label
/// does not compile.
pub(super) fn icon_button(
    palette: CadencePalette,
    id: impl Into<ElementId>,
    name: CadenceIcon,
    label: impl Into<SharedString>,
) -> Button {
    icon_button_with(palette, id, name, 17., label)
}

/// The same icon-only button with a size of its own.
pub(super) fn icon_button_with(
    palette: CadencePalette,
    id: impl Into<ElementId>,
    name: CadenceIcon,
    size: f32,
    label: impl Into<SharedString>,
) -> Button {
    button(palette, id)
        .size(tokens::CONTROL_SIZE)
        .flex_none()
        .rounded(px(20.))
        .text_color(rgb(palette.text_primary))
        .hover(|style| style.bg(rgb(palette.control)))
        .map(|button| hint(button, label.into()))
        .child(icon(name, size, palette.text_primary))
}

/// An icon button that stays switched on: a quiet fill and the accent say
/// so, the way a playing track says it in its list. The label names what a
/// click does next, so it changes with the state too.
pub(super) fn icon_toggle(
    palette: CadencePalette,
    id: impl Into<ElementId>,
    name: CadenceIcon,
    label: impl Into<SharedString>,
    on: bool,
) -> Button {
    button(palette, id)
        .size(tokens::CONTROL_SIZE)
        .flex_none()
        .rounded(px(20.))
        .when(on, |button| button.bg(rgb(palette.selected)))
        .hover(|style| style.bg(rgb(palette.control)))
        .map(|button| hint(button, label.into()))
        .child(icon(
            name,
            17.,
            if on {
                palette.link
            } else {
                palette.text_primary
            },
        ))
}

/// The drawn part of a slider: a thin track, its filled part, and a thumb
/// that shows while the pointer is over `group` or `held` keeps it up.
pub(super) fn slider_track(
    palette: CadencePalette,
    fraction: f32,
    group: &'static str,
    held: bool,
) -> Div {
    const THUMB: f32 = 12.;
    div()
        .relative()
        .w_full()
        .h(px(SLIDER_TRACK_HEIGHT))
        .rounded(px(SLIDER_TRACK_HEIGHT / 2.))
        .bg(rgb(palette.control_hover))
        .child(
            div()
                .w(relative(fraction))
                .h_full()
                .rounded(px(SLIDER_TRACK_HEIGHT / 2.))
                .bg(rgb(palette.text_primary)),
        )
        .child(
            div()
                .absolute()
                .left(relative(fraction))
                .ml(px(-THUMB / 2.))
                .top(px((SLIDER_TRACK_HEIGHT - THUMB) / 2.))
                .size(px(THUMB))
                .rounded_full()
                .bg(rgb(palette.text_primary))
                .when(!held, |thumb| {
                    thumb
                        .invisible()
                        .group_hover(group, |style| style.visible())
                }),
        )
}

/// Digits of one width, so times line up in a column and a running clock
/// does not shift.
pub(super) fn tabular_digits() -> gpui_kit::FontFeatures {
    gpui_kit::FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

/// The heart that adds a track to Spotify's Liked Songs. The player bar
/// and the track rows both show one, and they are the same action, so they
/// are the same control. The caller supplies the click and the name the
/// heart announces, which can follow the state the caller already knows.
/// Without a name the heart is inert.
pub(super) fn liked_heart(
    palette: CadencePalette,
    id: impl Into<ElementId>,
    liked: bool,
    label: impl Into<SharedString>,
) -> Button {
    button(palette, id)
        .size(px(LIKED_HEART_SIZE))
        .flex_none()
        .rounded(px(LIKED_HEART_SIZE / 2.))
        .map(|button| hint(button, label.into()))
        .child(icon(
            if liked {
                CadenceIcon::HeartFill
            } else {
                CadenceIcon::Heart
            },
            15.,
            if liked { palette.link } else { palette.text },
        ))
}

pub(super) fn menu_item(
    palette: CadencePalette,
    id: impl Into<ElementId>,
    name: CadenceIcon,
    label: &'static str,
    destructive: bool,
) -> Button {
    let color = if destructive {
        palette.danger
    } else {
        palette.text
    };
    button(palette, id)
        .w_full()
        .h(px(36.))
        .px(px(10.))
        .justify_start()
        .gap(px(10.))
        .rounded(px(8.))
        .text_size(tokens::BODY_TEXT)
        .text_color(rgb(color))
        .hover(|style| style.bg(rgb(palette.control_hover)))
        .child(icon(name, 15., color))
        .child(label)
}

pub(super) fn text_menu_item(
    palette: CadencePalette,
    id: impl Into<ElementId>,
    label: &'static str,
) -> Button {
    button(palette, id)
        .w_full()
        .h(px(36.))
        .px(px(12.))
        .justify_start()
        .rounded(px(8.))
        .text_size(tokens::BODY_TEXT)
        .text_color(rgb(palette.text))
        .hover(|style| style.bg(rgb(palette.control_hover)))
        .child(label)
}

/// The name of a setting with what it does under it.
pub(super) fn setting_text(
    palette: CadencePalette,
    title: &'static str,
    detail: impl Into<SharedString>,
) -> Div {
    div()
        .min_w_0()
        .child(
            div()
                .text_size(px(14.))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(rgb(palette.text_primary))
                .child(title),
        )
        .child(
            div()
                .mt(px(2.))
                .text_size(px(13.))
                .line_height(relative(1.45))
                .text_color(rgb(palette.text_muted))
                .child(detail.into()),
        )
}

/// The outlined secondary button used by the setup screens and settings.
pub(super) fn settings_button(
    palette: CadencePalette,
    id: impl Into<ElementId>,
    label: &'static str,
) -> Button {
    button(palette, id)
        .h(tokens::CONTROL_SIZE)
        .px(px(14.))
        .rounded(tokens::CONTROL_RADIUS)
        .border_1()
        .border_color(rgb(palette.border))
        .bg(rgb(palette.surface))
        .text_size(tokens::BODY_TEXT)
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .text_color(rgb(palette.text_primary))
        .hover(|style| style.bg(rgb(palette.control_hover)))
        .child(label)
}

/// Public policy for this release, available even before the first Store listing.
pub(super) fn privacy_policy_button(palette: CadencePalette) -> Button {
    button(palette, "privacy-policy")
        .h(tokens::CONTROL_SIZE)
        // Only text until hovered, so the text and not the padding sits on
        // the column's edge.
        .px(px(12.))
        .ml(px(-12.))
        .rounded(tokens::CONTROL_RADIUS)
        .text_size(tokens::BODY_TEXT)
        .text_color(rgb(palette.text_muted))
        .hover(|style| style.bg(rgb(palette.control_hover)))
        .child("Privacy policy")
        .on_click(|_, _, cx| {
            cx.open_url("https://github.com/ForeverInLaw/windence/blob/bf02ecc9bb810814b4aa469e6583c4e5342d1f89/PRIVACY.md");
        })
}

pub(super) fn menu_surface(palette: CadencePalette) -> Div {
    div()
        .occlude()
        .w(tokens::MENU_WIDTH)
        .p(px(6.))
        .rounded(tokens::CONTAINER_RADIUS)
        .bg(rgb(palette.surface_raised))
        .border_1()
        .border_color(rgb(palette.border))
        .shadow_lg()
        .flex()
        .flex_col()
        .text_size(tokens::BODY_TEXT)
}

/// A page subtitle that reports a background refresh without replacing the
/// contents already on screen.
pub(super) fn revalidating_detail(detail: impl Into<String>, refreshing: bool) -> String {
    let detail = detail.into();
    if refreshing {
        format!("{detail} · refreshing…")
    } else {
        detail
    }
}

pub(super) fn section_label(palette: CadencePalette, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(tokens::BODY_TEXT)
        .font_weight(gpui_kit::FontWeight::MEDIUM)
        .text_color(rgb(palette.text_muted))
        .child(text.into())
}

pub(super) fn empty_state(palette: CadencePalette, text: impl Into<SharedString>) -> Div {
    div()
        .p(px(24.))
        .rounded(px(12.))
        .bg(rgb(palette.surface_hover))
        .text_size(px(14.))
        // Muted text is too faint on this fill in the light theme.
        .text_color(rgb(palette.text))
        .child(text.into())
}

/// One solid shape of a loading placeholder.
pub(super) fn placeholder(palette: CadencePalette, width: f32, height: f32, radius: f32) -> Div {
    div()
        .w(px(width))
        .h(px(height))
        .flex_none()
        .rounded(px(radius))
        .bg(rgb(palette.control))
}

/// Stands in for a list of tracks or playlists while it loads, in the shape
/// the rows will take, with or without their covers. `label` says what is
/// loading to a screen reader.
pub(super) fn loading_list(
    palette: CadencePalette,
    label: impl Into<SharedString>,
    covers: bool,
) -> AnyElement {
    /// Uneven name lengths, so the shapes read as a list and not a grid.
    const NAMES: [f32; 8] = [168., 124., 196., 148., 212., 116., 180., 140.];
    div()
        .id("loading-list")
        .aria_label(label.into())
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .child(pulse(
            div().children(NAMES.map(|name| {
                div()
                    .h(px(track_row::ROW_HEIGHT))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .when(covers, |row| {
                        row.child(placeholder(palette, 40., 40., ARTWORK_RADIUS))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(placeholder(palette, name, 10., 5.))
                            .child(placeholder(palette, name * 0.6, 8., 4.)),
                    )
            })),
            "loading-list-pulse",
        ))
        .into_any_element()
}

/// Corner radii for cover art. Small on purpose: Spotify's design rules
/// allow 4px on small covers and 8px on large ones, so the art stays whole.
pub(super) const ARTWORK_RADIUS: f32 = 4.;
pub(super) const LARGE_ARTWORK_RADIUS: f32 = 8.;

pub(super) fn artwork(
    palette: CadencePalette,
    image_cache: &Entity<image_cache::BoundedImageCache>,
    url: Option<&str>,
    size: f32,
    radius: f32,
    fallback_icon: CadenceIcon,
) -> gpui_kit::AnyElement {
    let frame = div()
        .relative()
        .size(px(size))
        .flex_none()
        .rounded(px(radius))
        .overflow_hidden()
        .bg(rgb(palette.control));
    let contents = if let Some(url) = url {
        frame.child(
            img(url.to_owned())
                .image_cache(image_cache)
                .size_full()
                .rounded(px(radius))
                .object_fit(gpui_kit::ObjectFit::Cover),
        )
    } else {
        frame.flex().items_center().justify_center().child(icon(
            fallback_icon,
            size * 0.3,
            palette.text_muted,
        ))
    };
    // The edge is drawn over the image: beneath it, the frame's own fill
    // shows through as a coloured fringe.
    contents
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius))
                .border_1()
                .border_color(palette.media_border),
        )
        .into_any_element()
}

pub(super) fn profile_avatar(
    url: Option<&str>,
    initials: impl Into<SharedString>,
) -> gpui_kit::AnyElement {
    let avatar = Avatar::new().with_size(px(40.)).border_0().name(initials);
    if let Some(url) = url {
        avatar.src(url.to_owned()).into_any_element()
    } else {
        avatar.into_any_element()
    }
}

pub(super) fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|part| part.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}

/// The name and the quieter line under a card's cover.
pub(super) fn card_caption(
    palette: CadencePalette,
    name: impl Into<SharedString>,
    detail: impl Into<SharedString>,
) -> Div {
    div()
        .w_full()
        .child(
            div()
                .truncate()
                .text_size(px(14.))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(rgb(palette.text_primary))
                .child(name.into()),
        )
        .child(
            div()
                .truncate()
                .text_size(px(13.))
                .text_color(rgb(palette.text_muted))
                .child(detail.into()),
        )
}

/// The large title a page opens with.
pub(super) fn page_title(palette: CadencePalette, title: impl Into<SharedString>) -> Div {
    div()
        .text_size(tokens::PAGE_TITLE_TEXT)
        .line_height(tokens::PAGE_TITLE_LINE_HEIGHT)
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .text_color(rgb(palette.text_primary))
        .child(title.into())
}

/// The subtitle line under a page title.
pub(super) fn page_detail(palette: CadencePalette, detail: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(14.))
        .text_color(rgb(palette.text_muted))
        .child(detail.into())
}

/// The title and subtitle every page opens with.
pub(super) fn page_heading(
    palette: CadencePalette,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
) -> Div {
    div()
        .flex()
        .items_end()
        .justify_between()
        .gap(px(24.))
        .mb(px(24.))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(page_title(palette, title))
                .child(page_detail(palette, detail)),
        )
}

/// The frame every page's contents sit in. It has no bottom padding: lists
/// scroll down to the player bar instead of being cut off above it.
pub(super) fn page(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .size_full()
        .min_h_0()
        .flex()
        .flex_col()
        .px(px(PAGE_PADDING))
}
