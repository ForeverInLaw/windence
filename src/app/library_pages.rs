use super::*;

use super::icons::CadenceIcon;
use gpui_kit::TestSupportExt as _;
use page::PageEvent;

/// One of the track collections the library keeps for the signed-in account.
///
/// The two read different slices of `Library` and word themselves
/// differently, but the page around them is the same, so they share one entity.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LibrarySection {
    LikedSongs,
    Recent,
}

/// The persistence key under which Liked Songs remembers its sort.
const LIKED_SORT_KEY: &str = "liked";

impl LibrarySection {
    fn page_id(self) -> &'static str {
        match self {
            Self::LikedSongs => "liked-songs-page",
            Self::Recent => "recent-page",
        }
    }

    fn list_id(self) -> &'static str {
        match self {
            Self::LikedSongs => "liked-tracks",
            Self::Recent => "recent-tracks",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::LikedSongs => "Liked Songs",
            Self::Recent => "Recently played",
        }
    }

    fn empty_message(self) -> &'static str {
        match self {
            Self::LikedSongs => "No liked songs yet",
            Self::Recent => "No listening history yet",
        }
    }

    fn loading_message(self) -> &'static str {
        match self {
            Self::LikedSongs => "Loading liked songs…",
            Self::Recent => "Loading listening history…",
        }
    }

    fn tracks(self, library: &library::Library) -> Arc<[model::ListedTrack]> {
        match self {
            Self::LikedSongs => library.liked_tracks().clone(),
            Self::Recent => library.recently_played().clone(),
        }
    }

    /// Which lists remember their sort: Spotify's own collections. The local
    /// history keeps plain headers.
    fn context_id(self) -> Option<&'static str> {
        match self {
            Self::LikedSongs => Some(LIKED_SORT_KEY),
            Self::Recent => None,
        }
    }

    /// Whether an empty collection means "nothing here" rather than "not yet".
    /// Liked songs come from Spotify; the history is local state.
    fn loaded(self, library: &library::Library) -> bool {
        match self {
            Self::LikedSongs => library.loaded(),
            Self::Recent => library.local_loaded(),
        }
    }

    fn detail(self, library: &library::Library, track_count: usize) -> String {
        match self {
            Self::LikedSongs => components::revalidating_detail(
                if library.loaded() {
                    format!("{track_count} tracks loaded from Spotify")
                } else {
                    "Liked on Spotify".to_owned()
                },
                library.reloading(),
            ),
            Self::Recent => "Listening history".to_owned(),
        }
    }
}

/// A saved collection of tracks, listed straight from the library.
pub(super) struct LibraryTracksPage {
    section: LibrarySection,
    library: Entity<library::Library>,
    tracks: Entity<track_list::TrackList>,
    _tracks_subscription: Subscription,
}

impl EventEmitter<PageEvent> for LibraryTracksPage {}

impl LibraryTracksPage {
    pub(super) fn new(section: LibrarySection, cx: &mut Context<Self>) -> Self {
        let tracks = cx.new(|cx| track_list::TrackList::new(cx));
        Self {
            section,
            library: services::AppServices::library(cx),
            _tracks_subscription: page::forward(&tracks, cx),
            tracks,
        }
    }

    /// Takes down any open row menu, for a route change no click drove.
    pub(super) fn close_menus(&mut self, cx: &mut Context<Self>) {
        self.tracks.update(cx, |list, cx| list.close_menu(cx));
    }

    /// The list the page can show, whatever is on screen.
    pub(super) fn track_list_entity(&self) -> Entity<track_list::TrackList> {
        self.tracks.clone()
    }
}

impl Render for LibraryTracksPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = appearance::Appearance::palette(cx);
        let section = self.section;
        let (tracks, loaded, detail) = {
            let library = self.library.read(cx);
            let tracks = section.tracks(library);
            (
                tracks.clone(),
                section.loaded(library),
                section.detail(library, tracks.len()),
            )
        };
        let content = if tracks.is_empty() {
            let message = if loaded {
                section.empty_message()
            } else {
                section.loading_message()
            };
            components::empty_state(palette, message).into_any_element()
        } else {
            self.tracks.update(cx, |list, cx| {
                list.show(
                    section.list_id(),
                    tracks,
                    track_list::ListContext {
                        id: section.context_id().map(str::to_owned),
                        ..Default::default()
                    },
                    cx,
                )
            });
            self.tracks.clone().into_any_element()
        };

        components::page(section.page_id())
            .pt(px(12.))
            .child(components::page_heading(palette, section.title(), detail))
            .child(content)
    }
}

/// Every playlist the account follows on Spotify, in Spotify's own order.
pub(super) struct PlaylistsPage {
    library: Entity<library::Library>,
    playlists: Entity<track_list::PlaylistList>,
    /// Whether the sort menu is open. A click anywhere else closes it.
    sort_menu_open: bool,
    search_input: Entity<InputState>,
    /// Counts the searches typed, so each new one shows its matches from
    /// the top instead of where the last list was scrolled.
    search_generation: usize,
    /// The width the page's content spans, which says whether an idle
    /// search field folds into its magnifier.
    content_width: f32,
    _playlists_subscription: Subscription,
    _search_subscription: Subscription,
}

impl EventEmitter<PageEvent> for PlaylistsPage {}

impl PlaylistsPage {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let playlists = cx.new(|cx| track_list::PlaylistList::new(cx));
        let library = services::AppServices::library(cx);
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(PLAYLIST_SEARCH_LABEL)
                .clean_on_escape()
        });
        let search_subscription =
            cx.subscribe(&search_input, |page, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = input.read(cx).value();
                    page.search_generation += 1;
                    page.library
                        .update(cx, |library, cx| library.set_playlist_filter(&query, cx));
                }
            });
        // The library outlives the window. A filter left by the page of a
        // closed window would hide rows behind a field that is now empty.
        library.update(cx, |library, cx| library.set_playlist_filter("", cx));
        Self {
            library,
            sort_menu_open: false,
            search_input,
            search_generation: 0,
            // Replaced with the real value before the first paint.
            content_width: 0.,
            _playlists_subscription: page::forward(&playlists, cx),
            _search_subscription: search_subscription,
            playlists,
        }
    }

    /// Takes the content width the workspace derived for this frame.
    pub(super) fn set_content_width(&mut self, width: f32, cx: &mut Context<Self>) {
        if self.content_width != width {
            self.content_width = width;
            cx.notify();
        }
    }

    pub(super) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.search_input.read(cx).focus_handle(cx), cx);
    }

    /// The field that narrows the list, sized by the caller.
    fn search_field(&self, palette: CadencePalette, window: &Window, cx: &App) -> Stateful<Div> {
        components::search_field(
            palette,
            &self.search_input,
            "playlist-library-search-input",
            PLAYLIST_SEARCH_LABEL,
            window,
            cx,
        )
        .id("playlist-library-search-field")
    }

    /// Takes down the sort menu, for a route change no click drove.
    pub(super) fn close_menus(&mut self, cx: &mut Context<Self>) {
        if self.sort_menu_open {
            self.sort_menu_open = false;
            cx.notify();
        }
    }

    /// The control that names the order and offers the others. Only the
    /// modes that can work in the current state are listed.
    fn sort_control(&mut self, palette: CadencePalette, cx: &mut Context<Self>) -> Div {
        let active = self.library.read(cx).playlist_sort();
        let available = self.library.read(cx).available_sorts();
        let menu = self.sort_menu_open.then(|| {
            available
                .into_iter()
                .fold(
                    components::menu_surface(palette)
                        .w(px(180.))
                        .on_mouse_up_out(
                            gpui_kit::MouseButton::Left,
                            cx.listener(|this, _, _, cx| this.close_menus(cx)),
                        )
                        .on_mouse_down(
                            gpui_kit::MouseButton::Left,
                            cx.listener(|_, _, _, cx| cx.stop_propagation()),
                        )
                        .with_animation(
                            "sort-menu-open",
                            Animation::new(QUICK).with_easing(smooth_out()),
                            move |menu, delta| {
                                menu.opacity(SCALE_STEP + (1. - SCALE_STEP) * delta)
                                    .top(px(MENU_OPEN_INSET * (1. - delta)))
                            },
                        ),
                    |menu, mode| {
                        menu.child(
                            components::text_menu_item(
                                palette,
                                (
                                    ElementId::from("playlist-sort-option"),
                                    SharedString::from(mode.as_str()),
                                ),
                                mode.label(),
                            )
                            .when(mode == active, |item| {
                                item.text_color(rgb(palette.text_primary))
                                    .bg(rgb(palette.selection))
                            })
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.sort_menu_open = false;
                                    this.library.update(cx, |library, cx| {
                                        library.set_playlist_sort(mode, cx)
                                    });
                                    cx.notify();
                                },
                            )),
                        )
                    },
                )
                .into_any_element()
        });

        div()
            .relative()
            .child(
                components::pill(palette, "playlist-sort", active.label(), false).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.sort_menu_open = !this.sort_menu_open;
                        cx.notify();
                    }),
                ),
            )
            .when_some(menu, |anchor, menu| {
                // Anchored elements start at the parent's own top-left, so
                // the drop is offset by the pill's height to sit under it.
                anchor.child(deferred(
                    anchored()
                        .offset(point(px(0.), px(components::PILL_HEIGHT + 4.)))
                        .anchor(Anchor::TopLeft)
                        .snap_to_window_with_margin(px(8.))
                        .child(menu),
                ))
            })
    }
}

/// The placeholder and accessible name of the playlist list's search field.
const PLAYLIST_SEARCH_LABEL: &str = "Search in Your Library";

impl Render for PlaylistsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = appearance::Appearance::palette(cx);
        let (rows, loaded, detail) = {
            let library = self.library.read(cx);
            (
                library.playlist_rows().clone(),
                library.loaded(),
                components::revalidating_detail("Your Spotify playlists", library.reloading()),
            )
        };
        let searching = !self.search_input.read(cx).value().trim().is_empty();
        let content = if rows.is_empty() && searching {
            components::empty_state(palette, "No playlists match your search")
                .id("playlist-library-no-results")
                .test_support()
                .into_any_element()
        } else if rows.is_empty() {
            let message = if loaded {
                "No playlists yet"
            } else {
                "Loading playlists…"
            };
            components::empty_state(palette, message).into_any_element()
        } else {
            self.playlists.update(cx, |list, cx| {
                list.show(("spotify-playlists", self.search_generation), rows, cx)
            });
            self.playlists.clone().into_any_element()
        };
        // A wide page keeps the field beside the sort. A narrow one has no
        // room there: it shows a magnifier, and the open field takes its
        // own row under the heading.
        let narrow = uses_compact_content_layout(self.content_width);
        let search_open = {
            let input = self.search_input.read(cx);
            !input.value().is_empty() || input.focus_handle(cx).is_focused(window)
        };
        let header_search = if !narrow {
            Some(
                self.search_field(palette, window, cx)
                    .w(px(260.))
                    .into_any_element(),
            )
        } else if !search_open {
            Some(
                components::icon_button(
                    palette,
                    "playlist-library-search-open",
                    CadenceIcon::Search,
                    PLAYLIST_SEARCH_LABEL,
                )
                .on_click(cx.listener(|this, _, window, cx| this.focus_search(window, cx)))
                .into_any_element(),
            )
        } else {
            None
        };
        let row_search = (narrow && search_open).then(|| {
            self.search_field(palette, window, cx)
                .w_full()
                .max_w(px(400.))
                .mb(px(16.))
        });
        let sort_control = self.sort_control(palette, cx);

        components::page("playlists-page")
            .pt(px(12.))
            .child(
                components::page_heading(palette, "Playlists", detail).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .children(header_search)
                        .child(div().flex_none().child(sort_control)),
                ),
            )
            .children(row_search)
            .child(content)
    }
}
