use super::*;

use gpui_kit::{ClickEvent, ScrollStrategy, TestSupportExt as _, UniformListScrollHandle};
use page::PageEvent;

pub(super) enum PlaylistListEvent {
    LoadMore,
    Complete,
    Play(usize),
}

/// What a track list is showing.
///
/// `id` is the sort persistence key and the identity the DJ rules test; a
/// list without one keeps plain headers and no memory. `uri` names the same
/// context to Spotify, so a row that starts playback can move the playlist
/// to the top of the library. `kind` gates Smart Shuffle.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ListContext {
    pub(super) id: Option<String>,
    pub(super) uri: Option<String>,
    pub(super) kind: ContextKind,
}

impl ListContext {
    /// The context of one Spotify playlist, which sorts, remembers its sort,
    /// and rises in the library list when it is played.
    pub(super) fn playlist(playlist: &model::Playlist) -> Self {
        Self {
            id: Some(playlist.source_id.clone()),
            uri: Some(library_index::playlist_uri(&playlist.source_id)),
            kind: ContextKind::Collection,
        }
    }
}

/// A virtualized table of tracks with a per-row action menu.
///
/// The list owns which row's menu is open, and a click landing anywhere else
/// dismisses it. Dismissal that no click drives -- a keyboard route change, a
/// scroll outside the table -- is the workspace's to trigger, via
/// `close_menu`, because the menu outlives the page going off screen.
///
/// Lists whose context dates and sorts its tracks (playlists, liked songs)
/// name themselves in their [`ListContext`]; clicking their headers cycles
/// Title/Album/Date added through A-Z, Z-A, and back to the default order,
/// and the choice survives restarts. Search hides rows without narrowing
/// playback. A selected row starts its occurrence in the full sorted context.
pub(super) struct TrackList {
    /// Set by `show`, which always runs before the list is first painted.
    id: Option<ElementId>,
    /// The context's tracks in default order: the sequence Spotify reports.
    listed: Arc<[model::ListedTrack]>,
    /// Display position to index into `listed`; identity while unsorted.
    order: Arc<[usize]>,
    /// Visible row positions in the full sorted order. Filtering never changes the queue.
    visible: Vec<usize>,
    filter: SearchQuery,
    scroll_handle: UniformListScrollHandle,
    /// What is being shown, and so how playback starting from a row is
    /// reported.
    context: ListContext,
    sort: Option<model::ListSort>,
    /// The row whose action menu is open, keyed by source ID and row index so
    /// the same track appearing twice opens only the row that was clicked.
    menu_open: Option<String>,
    /// Album already on screen, whose "Go to album" entry would go nowhere.
    current_album_id: Option<String>,
    library: Entity<library::Library>,
    player: Entity<player::Player>,
    image_cache: Entity<image_cache::BoundedImageCache>,
    /// The width the workspace gives this list: the window minus the
    /// sidebar. The column tiers read it instead of the window width, so
    /// collapsing the rail widens the table the same frame.
    content_width: f32,
    delegate_play: bool,
    has_more: bool,
    paging_busy: bool,
    scrolled_for_more: bool,
    more_requested: bool,
}

impl EventEmitter<PageEvent> for TrackList {}
impl EventEmitter<PlaylistListEvent> for TrackList {}

impl TrackList {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            id: None,
            listed: Arc::default(),
            order: Arc::default(),
            visible: Vec::new(),
            filter: SearchQuery::default(),
            scroll_handle: UniformListScrollHandle::new(),
            context: ListContext::default(),
            sort: None,
            menu_open: None,
            current_album_id: None,
            library: services::AppServices::library(cx),
            player: services::AppServices::player(cx),
            image_cache: services::AppServices::image_cache(cx),
            // Replaced with the real value before the first paint.
            content_width: 0.,
            delegate_play: false,
            has_more: false,
            paging_busy: false,
            scrolled_for_more: false,
            more_requested: false,
        }
    }

    /// Takes the content width the workspace derived for this frame.
    pub(super) fn set_content_width(&mut self, width: f32, cx: &mut Context<Self>) {
        if self.content_width != width {
            self.content_width = width;
            cx.notify();
        }
    }

    /// The content width the workspace last pushed, for other views that
    /// key on the same space.
    pub(super) fn content_width(&self) -> f32 {
        self.content_width
    }

    /// Shows `listed` under `id`, which pages vary per playlist or album so
    /// that opening a different one starts back at the top of the list.
    /// `context` says what is being shown; see [`ListContext`].
    ///
    /// Pages call this from `render`, so the early return below is what keeps
    /// the notify cycle finite: callers must pass a stored `Arc` clone, not a
    /// slice rebuilt every frame, or every render schedules another one.
    pub(super) fn show(
        &mut self,
        id: impl Into<ElementId>,
        listed: Arc<[model::ListedTrack]>,
        context: ListContext,
        cx: &mut Context<Self>,
    ) {
        let id = Some(id.into());
        if self.id == id && self.context == context && Arc::ptr_eq(&self.listed, &listed) {
            return;
        }
        if self.context.id != context.id {
            // A different context took over the list; restore whatever the
            // listener last chose for it. Storage trouble degrades silently
            // to the default order rather than blocking the page.
            self.sort = context
                .id
                .as_deref()
                .and_then(|key| services::AppServices::list_sort(key, cx));
        }
        if self.id != id {
            self.scroll_handle
                .scroll_to_item_strict(0, ScrollStrategy::Top);
        }
        self.id = id;
        self.listed = listed;
        self.context = context;
        self.menu_open = None;
        self.more_requested = false;
        self.refresh_order();
        cx.notify();
    }

    /// Recomputes the display permutation from the stored sort. Called on
    /// every content or sort change, so the two can never disagree.
    fn refresh_order(&mut self) {
        self.order = model::list_order(&self.listed, self.sort).into();
        self.refresh_visible();
    }

    /// Filters visible rows while retaining the complete sorted playback context.
    pub(super) fn set_filter(&mut self, query: &str, cx: &mut Context<Self>) {
        let filter = SearchQuery::new(query);
        if self.filter == filter {
            return;
        }
        self.filter = filter;
        self.menu_open = None;
        self.refresh_visible();
        self.scroll_handle
            .scroll_to_item_strict(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn refresh_visible(&mut self) {
        self.visible = self
            .order
            .iter()
            .enumerate()
            .filter_map(|(position, &default_index)| {
                let track = &self.listed[default_index].track;
                self.filter
                    .matches([&track.title, &track.artist, &track.album].map(String::as_str))
                    .then_some(position)
            })
            .collect();
    }

    /// The complete sorted context. Search only hides rows and never narrows playback.
    pub(super) fn sorted_context_tracks(&self) -> Vec<model::Track> {
        self.order
            .iter()
            .filter_map(|&default_index| self.listed.get(default_index))
            .map(|entry| entry.track.clone())
            .collect()
    }

    pub(super) fn sorted_position(&self, default_index: usize) -> Option<usize> {
        self.order.iter().position(|&index| index == default_index)
    }

    pub(super) fn sorted(&self) -> bool {
        self.sort.is_some()
    }

    pub(super) fn set_paging(&mut self, has_more: bool, busy: bool, cx: &mut Context<Self>) {
        self.delegate_play = true;
        if self.has_more == has_more && self.paging_busy == busy {
            return;
        }
        self.has_more = has_more;
        self.paging_busy = busy;
        if !busy {
            self.more_requested = false;
        }
        if busy || !has_more {
            self.scrolled_for_more = false;
        }
        cx.notify();
    }

    /// Moves `column`'s header to its next state and remembers the choice.
    fn toggle_sort(&mut self, column: model::ListSortColumn, cx: &mut Context<Self>) {
        let Some(key) = self.context.id.clone() else {
            return;
        };
        self.sort = model::ListSort::cycle(self.sort, column);
        services::AppServices::set_list_sort(&key, self.sort, cx);
        self.menu_open = None;
        self.refresh_order();
        if self.has_more {
            cx.emit(PlaylistListEvent::Complete);
        }
        cx.notify();
    }

    /// Whether every row belongs to the album the page is about, which makes
    /// a cover and an album name in each of them noise.
    fn shows_one_album(&self) -> bool {
        self.current_album_id.is_some()
    }

    /// Suppresses the "Go to album" entry for the album the page is showing.
    pub(super) fn set_current_album_id(
        &mut self,
        source_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.current_album_id != source_id {
            self.current_album_id = source_id;
            cx.notify();
        }
    }

    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu_open.take().is_some() {
            cx.notify();
        }
    }

    fn row(
        &mut self,
        visible_index: usize,
        columns: TrackTableColumns,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(&index) = self.visible.get(visible_index) else {
            return div().into_any_element();
        };
        let Some(&default_index) = self.order.get(index) else {
            return div().into_any_element();
        };
        let Some(entry) = self.listed.get(default_index).cloned() else {
            return div().into_any_element();
        };
        let palette = appearance::Appearance::palette(cx);
        let player = self.player.read(cx);
        let is_current_track = player.is_current_track(&entry.track);
        let playback = match (is_current_track, player.playing()) {
            (false, _) => track_row::RowPlayback::Idle,
            (true, true) => track_row::RowPlayback::Playing,
            (true, false) => track_row::RowPlayback::Paused,
        };
        let liked = self.library.read(cx).is_liked(&entry.track);
        let menu_key = format!("{}:{index}", entry.track.source_id);
        let menu_open = self.menu_open.as_deref() == Some(menu_key.as_str());
        let menu = menu_open
            .then(|| self.action_menu(&entry.track, index, is_current_track, cx))
            .map(IntoElement::into_any_element);
        let liked_track = entry.track.clone();
        let mut row = track_row::TrackRow::new(
            index,
            default_index + 1,
            entry.track,
            palette,
            self.image_cache.clone(),
            columns,
        )
        .playback(playback)
        .artwork(!self.shows_one_album())
        .on_open(cx.listener(|_, event: &PageEvent, _, cx| cx.emit(event.clone())))
        .liked(liked)
        .menu(menu_open, menu)
        .on_liked(cx.listener(move |this, _, _, cx| {
            this.library.update(cx, |library, cx| {
                library.set_liked(liked_track.clone(), !liked, cx)
            });
        }))
        .on_toggle_menu(cx.listener(move |this, _, _, cx| {
            this.menu_open = (!menu_open).then(|| menu_key.clone());
            cx.notify();
        }));
        if !self.context.id.as_deref().is_some_and(dj::row_play_hidden) {
            row = row.on_play(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if !is_current_track {
                    this.play_from(index, cx);
                } else if event.click_count() == 1 {
                    // The second half of a double click lands on the track
                    // the first half started, and must not pause it.
                    this.player.update(cx, |player, cx| player.toggle(cx));
                }
            }));
        }
        if let Some(added_at) = entry.added_at {
            row = row.added_label(track_row::format_added_at(chrono::Utc::now(), added_at));
        }
        row.into_any_element()
    }

    /// Starts the selected occurrence in the complete sorted context.
    fn play_from(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.delegate_play {
            if let Some(&default_index) = self.order.get(index) {
                cx.emit(PlaylistListEvent::Play(default_index));
            }
            return;
        }
        let tracks = self.sorted_context_tracks();
        let kind = self.context.kind;
        let uri = self.context.uri.clone();
        self.player.update(cx, |player, cx| {
            player.play_context(tracks, index, kind, uri, cx)
        });
    }

    fn action_menu(
        &self,
        track: &model::Track,
        index: usize,
        is_current_track: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = appearance::Appearance::palette(cx);
        let has_playback_context = self.player.read(cx).now_playing().is_some();
        let next_track = track.clone();
        let queue_track = track.clone();
        let radio_track = track.clone();
        let artist = track
            .artists
            .iter()
            .find(|artist| artist.source_id.is_some())
            .cloned();
        let album = track
            .album_ref
            .clone()
            .filter(|album| album.source_id.is_some())
            .filter(|album| album.source_id != self.current_album_id);
        let track_url = format!("https://open.spotify.com/track/{}", track.source_id);
        let separator = || {
            div()
                .mx(px(4.))
                .my(px(4.))
                .border_t_1()
                .border_color(rgb(palette.border))
        };

        // The anchor carries the position; the entrance is keyed per row so
        // each open starts at zero.
        let menu = components::menu_surface(palette)
            .on_mouse_up_out(
                gpui_kit::MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close_menu(cx)),
            )
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            );
        menu_entrance(menu, ("track-menu-open", index), 0.)
            .child(
                components::text_menu_item(palette, ("track-menu-play", index), "Play now")
                    .disabled(is_current_track)
                    .when(is_current_track, |item| {
                        item.cursor_default().text_color(rgb(palette.text_muted))
                    })
                    .when(!is_current_track, |item| {
                        item.on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.menu_open = None;
                            this.play_from(index, cx);
                        }))
                    }),
            )
            .child(
                components::text_menu_item(palette, ("track-menu-next", index), "Play next")
                    .disabled(!has_playback_context)
                    .when(!has_playback_context, |item| {
                        item.cursor_default().text_color(rgb(palette.text_muted))
                    })
                    .when(has_playback_context, |item| {
                        item.on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.menu_open = None;
                            this.player
                                .update(cx, |player, cx| player.play_next(next_track.clone(), cx));
                            cx.notify();
                        }))
                    }),
            )
            .child(
                components::text_menu_item(palette, ("track-menu-queue", index), "Add to queue")
                    .disabled(!has_playback_context)
                    .when(!has_playback_context, |item| {
                        item.cursor_default().text_color(rgb(palette.text_muted))
                    })
                    .when(has_playback_context, |item| {
                        item.on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.menu_open = None;
                            this.player.update(cx, |player, cx| {
                                player.append_to_queue(queue_track.clone(), cx)
                            });
                            cx.notify();
                        }))
                    }),
            )
            .child(
                components::text_menu_item(
                    palette,
                    ("track-menu-radio", index),
                    "Start track radio",
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.menu_open = None;
                    cx.emit(PageEvent::StartRadio(radio_track.clone()));
                    cx.notify();
                })),
            )
            .child(separator())
            .when_some(artist, |menu, artist| {
                menu.child(
                    components::text_menu_item(
                        palette,
                        ("track-menu-artist", index),
                        "Go to artist",
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.menu_open = None;
                        cx.emit(PageEvent::OpenArtist(artist.clone()));
                    })),
                )
            })
            .when_some(album, |menu, album| {
                menu.child(
                    components::text_menu_item(palette, ("track-menu-album", index), "Go to album")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.menu_open = None;
                            cx.emit(PageEvent::OpenAlbum(album.clone()));
                        })),
                )
            })
            .child(
                components::text_menu_item(
                    palette,
                    ("track-menu-spotify", index),
                    "Open track in Spotify",
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.menu_open = None;
                    cx.open_url(&track_url);
                    cx.notify();
                })),
            )
            .into_any_element()
    }
}

impl Render for TrackList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = appearance::Appearance::palette(cx);
        let mut columns = track_table_columns(self.content_width);
        // A context without dates never shows the column, however wide the
        // window: albums and search results have nothing to put in it.
        columns.date_added &= self.context.id.is_some();
        columns.album &= !self.shows_one_album();
        let sortable = self.context.id.is_some();
        // A list whose context does not sort renders inert labels even if a
        // stale sort survived in memory; the two never combine.
        let active_sort = sortable.then_some(self.sort).flatten();
        let header_action = |column| -> Option<track_row::RowCallback> {
            sortable.then(|| {
                Box::new(cx.listener(move |this, _, _, cx| this.toggle_sort(column, cx)))
                    as track_row::RowCallback
            })
        };
        let actions = track_row::TrackHeaderActions {
            title: header_action(model::ListSortColumn::Title),
            album: columns
                .album
                .then(|| header_action(model::ListSortColumn::Album))
                .flatten(),
            date_added: columns
                .date_added
                .then(|| header_action(model::ListSortColumn::DateAdded))
                .flatten(),
        };
        div()
            .id("track-list")
            .test_support()
            .flex_1()
            .min_h_0()
            // Grow to the rows, not past them: `flex_1` fills the space a
            // long list needs, and this cap ends a short one at its last row.
            .when(!self.visible.is_empty(), |list| {
                list.max_h(px(track_row::list_height(self.visible.len())))
            })
            .flex()
            .flex_col()
            .mx(px(-track_row::ROW_PADDING))
            .overflow_hidden()
            .on_scroll_wheel(cx.listener(|this, _, _, cx| {
                if this.has_more && !this.paging_busy && !this.more_requested {
                    this.scrolled_for_more = true;
                    cx.notify();
                }
            }))
            .child(track_row::track_list_header(
                palette,
                columns,
                active_sort,
                actions,
            ))
            .when(self.visible.is_empty(), |list| {
                list.child(
                    components::empty_state(palette, "No tracks match your search")
                        .mt(px(12.))
                        .mx(px(track_row::ROW_PADDING))
                        .id("track-list-no-results")
                        .test_support()
                        .aria_label("No tracks match your search"),
                )
            })
            .when(!self.visible.is_empty(), |list| {
                list.child(
                    uniform_list(
                        self.id
                            .clone()
                            .expect("show sets the id before first paint"),
                        self.visible.len(),
                        cx.processor(move |this, range: Range<usize>, _, cx| {
                            if this.has_more
                                && !this.paging_busy
                                && this.scrolled_for_more
                                && !this.more_requested
                                && range.end >= this.visible.len()
                            {
                                this.more_requested = true;
                                this.scrolled_for_more = false;
                                cx.emit(PlaylistListEvent::LoadMore);
                            }
                            range.map(|index| this.row(index, columns, cx)).collect()
                        }),
                    )
                    .track_scroll(&self.scroll_handle)
                    .flex_1()
                    .min_h_0(),
                )
            })
    }
}

/// A virtualized table of playlists.
pub(super) struct PlaylistList {
    /// Set by `show`, which always runs before the list is first painted.
    id: Option<ElementId>,
    rows: Arc<[library_index::LibraryRow]>,
    library: Entity<library::Library>,
    image_cache: Entity<image_cache::BoundedImageCache>,
}

impl EventEmitter<PageEvent> for PlaylistList {}

impl PlaylistList {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            id: None,
            rows: Arc::default(),
            library: services::AppServices::library(cx),
            image_cache: services::AppServices::image_cache(cx),
        }
    }

    /// Shows `rows` under `id`, which pages vary per content so that a new
    /// set starts back at the top. Same render-time contract as
    /// [`TrackList::show`]: pass a stored `Arc` clone, not a fresh slice.
    pub(super) fn show(
        &mut self,
        id: impl Into<ElementId>,
        rows: Arc<[library_index::LibraryRow]>,
        cx: &mut Context<Self>,
    ) {
        let id = Some(id.into());
        if self.id == id && Arc::ptr_eq(&self.rows, &rows) {
            return;
        }
        self.id = id;
        self.rows = rows;
        cx.notify();
    }

    /// One row: a playlist that opens its page, or a folder that opens and
    /// closes where it stands.
    fn row(
        &self,
        index: usize,
        row: library_index::LibraryRow,
        palette: CadencePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The page draws the pinned items at its top, and they are as
        // draggable there as they are in the sidebar: one library, one
        // hand-made order.
        let drag = self.pin_drag(&row, cx);
        match row {
            library_index::LibraryRow::Playlist { playlist, depth } => {
                let selected = playlist.clone();
                track_row::PlaylistRow::new(
                    index,
                    playlist,
                    depth,
                    palette,
                    self.image_cache.clone(),
                )
                .on_open(cx.listener(move |_, _, _, cx| {
                    cx.emit(PageEvent::OpenPlaylist(selected.clone()));
                }))
                .when_some(drag, track_row::PlaylistRow::draggable)
                .into_any_element()
            }
            library_index::LibraryRow::Folder {
                uri,
                name,
                depth,
                children,
                expanded,
            } => track_row::FolderRow::new(index, name, children, depth, expanded, palette)
                .when(!self.library.read(cx).filtering(), |row| {
                    row.on_toggle(cx.listener(move |this, _, _, cx| {
                        let uri = uri.clone();
                        this.library
                            .update(cx, |library, cx| library.toggle_folder(&uri, cx));
                    }))
                })
                .when_some(drag, track_row::FolderRow::draggable)
                .into_any_element(),
        }
    }

    /// The drag a row joins, when the account has this row pinned. Anything
    /// else in the list is sorted rather than arranged, so it stays put.
    fn pin_drag(
        &self,
        row: &library_index::LibraryRow,
        cx: &mut Context<Self>,
    ) -> Option<components::PinDrag> {
        let uri = row.uri();
        if !self.library.read(cx).is_pinned(&uri) {
            return None;
        }
        let target = uri.clone();
        Some(components::PinDrag::new(
            uri,
            row.label().to_owned(),
            cx.listener(move |this, dragged: &components::DraggedPin, _, cx| {
                let dragged = dragged.uri.clone();
                let target = target.clone();
                this.library
                    .update(cx, |library, cx| library.move_pin(&dragged, &target, cx));
            }),
        ))
    }
}

impl Render for PlaylistList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = appearance::Appearance::palette(cx);
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .mx(px(-track_row::ROW_PADDING))
            .overflow_hidden()
            .child(
                uniform_list(
                    self.id
                        .clone()
                        .expect("show sets the id before first paint"),
                    self.rows.len(),
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        let rows = this.rows.clone();
                        range
                            .filter_map(|index| {
                                rows.get(index)
                                    .cloned()
                                    .map(|row| this.row(index, row, palette, cx))
                            })
                            .collect()
                    }),
                )
                .flex_1()
                .min_h_0(),
            )
    }
}
