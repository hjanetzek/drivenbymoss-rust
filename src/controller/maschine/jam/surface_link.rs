// Written by Jürgen Moßgraber - mossgrabers.de
// (c) 2017-2026
// Licensed under LGPLv3 - http://www.gnu.org/licenses/lgpl-3.0.txt

//! The Maschine JAM as a page surface (doc/SURFACE_LINK.md, doc/HOST_PAGE_PLAN.md §5; not part of
//! Java): the pages of a source (the Electra One over the surface link, the host's pages) on the
//! grid and the touch strips.
//!
//! - **Entry and exit:** Select + CONTROL cycles: off → the next available source → … → off (the
//!   sources in their order, missing ones skipped; with one source it switches the surface on and
//!   off). Any other view or mode button (SONG, STEP, PAD MODE, MACRO, LEVEL, AUX, CONTROL) leaves
//!   it for its view or mode; a detach of the source leaves it too. The JAM's own modes and views
//!   come back.
//! - **Grid row 1:** the page list (6 pads, the window of the current page), its last two pads the
//!   previous / next page.
//! - **Grid rows 2-7:** the cells in their colors; a press selects a knob cell (and its row) or
//!   presses a pad cell; the selected cell blinks white. With control sets the cells outside the
//!   active one are dimmer. The Electra: left-aligned, up to 8 columns (its pages are 6 wide).
//!   The host: its **Grid layout** (6 × 6, one control set per row, `HostPageShow 6/6/6/1/grid`,
//!   as zynthian's Grid screen) in pad columns 2-7, columns 1 and 8 off ([`host_mapping`]: the
//!   client switches the mapping with the source). An 8-column host page (zynthian's Mini pages,
//!   a row of 8 cells each, doc/HOST_PAGE_PLAN.md §3.8): up to 6 Mini rows in pad columns 1-8
//!   ([`host_mini_mapping`], the client switches by the page's columns). A 4-column host page
//!   (zynthian's controller screens, a screen a row of a 4 × 4 page, doc/HOST_PAGE_PLAN.md §3.9):
//!   pad columns 1-4 of rows 2-5, the rows of the active control set (the paging window: one or
//!   two rows) lit, the others a level lower ([`host_screens_mapping`]).
//! - **Grid row 8:** the sections of the source (the host's processors); on an 8-column host page
//!   pads 1-4 the active row's 4 context buttons (the cells after the grid block), pads 5-8 off.
//! - **Strips:** the cells of the active row. The Electra: strips 1-8, with a 6-wide page strip 7
//!   the selected cell (fine) and strip 8 the first extra. The host: strips 2-7, 1 and 8 off; on
//!   an 8-column page strips 1-8; on a 4-column page the active set's cells in reading order
//!   (strips 1-4 its upper row, 5-8 its lower row; a set of one row 1-4). A swipe turns by the distance (relative, no jumps); with Shift
//!   in fine steps.
//! - **Main encoder:** the Electra: the selected cell (`selected.turn`); the host: the previous /
//!   next control set (a row; on a 4-column page the paging window), at the ends of a page the
//!   page (as on the host page strips). With Shift the
//!   selected cell, fine; its push resets the selected cell.
//! - **PAGE LEFT/RIGHT:** the previous / next page (with Select on the host: the previous / next
//!   section), **up / down:** the previous / next row,
//!   **left / right:** the previous / next control set (with sets), else the previous / next
//!   value of the selected cell (an envelope's handle).
//! - Without a source the grid shows a red cross.
//!
//! **The host page strips** (`Modes::HostStrips`, doc/HOST_PAGE_PLAN.md §5.1): with the host's
//! pages available, CONTROL cycles device parameters → host page strips → device parameters (the
//! strips take the user mode's place). The strips have a client of their own on the host's
//! **Grid layout** (rows of 6 cells, one control set per row, [`HostSource::grid`]): strips 2-7
//! are the 6 cells of the host's active row, strips 1 and 8 are off ([`strips_mapping`]); on an
//! 8-column page (Mini) strips 1-8 are its 8 cells ([`strips_mini_mapping`]), on a 4-column page
//! the active set's cells in reading order ([`strips_screens_mapping`]). The grid
//! keeps its view. The main encoder steps the row (at the first / last row of a page the previous
//! page's last row / the next page), as PAGE LEFT/RIGHT do; Select + PAGE LEFT/RIGHT the row
//! within the page, Select + a strip touch assigns the cell to a remote slot. Select + CONTROL
//! opens the full surface with the host source first (then the next sources, then off); leaving
//! it returns to the strips. [`sync`] keeps one `Shown` on: the strips' (`6/1/6/1/grid`) or the
//! full surface's (`6/6/6/1/grid`).

use std::rc::Rc;

use super::surface::{self as jam, FaderConfig};
use crate::framework::command::{shared, ContinuousCommand, SharedTrigger, TriggerCommand};
use crate::framework::ctx::Ctx;
use crate::framework::ids::{ButtonId, ContinuousId, Modes, Views};
use crate::controller::maschine::core::colors;
use crate::framework::page_surface::client::{EncoderFunction, EncoderKind, PadFunction, SharedClient, SurfaceClient, SurfaceMapping, UiColors};
use crate::framework::page_surface::view::{palette_index, palette_index_for_role, state_text, PageSurfaceMode, PageSurfaceView};
use crate::framework::page_surface::host::{HostSource, GRID_COLUMNS, MINI_COLUMNS, SCREEN_COLUMNS};
use crate::framework::color::ColorRole;
use crate::framework::page_surface::{ColorDepth, Input, LinkState, PageSource, Slot, SlotKind};
use crate::framework::surface_link::{LinkSource, DEFAULT_LINK};
use crate::framework::value_changer::RelativeEncoding;
use crate::midi::ButtonEvent;

/// The state of the surface in the JAM's state.
pub struct JamSurface {
    pub client: SharedClient,
    /// The host page strips: the host source in the Grid layout.
    pub strips: SharedClient,
    /// True while the JAM is the surface.
    pub active: bool,
    /// The view and the mode before the surface was switched on.
    previous: Option<(Option<Views>, Option<Modes>)>,
    /// The state text of the last notification while the source may still send its first model
    /// (after switching on or to another source): a changed text is notified again, so the
    /// notification shows the new title, not the one the client had before. With the number of
    /// polls left (about 2 s): later changes (e.g. another page) are no reason to notify.
    pending_text: Option<(String, u32)>,
    /// The source the surface was switched on with: Select + CONTROL cycles from it through the
    /// others and then switches off.
    start: usize,
}

/// The index of the host source (see [`sources`]).
pub const HOST_SOURCE: usize = 1;

/// The mapping of the full surface with the surface link (the Electra's pages, 6 wide): the
/// grid (cells left-aligned in up to 8 columns), its 8 touch strips (with a 6-wide page strip 7
/// the selected cell, fine, and strip 8 the first extra) and the encoder.
pub fn mapping() -> SurfaceMapping {
    let mut encoders: Vec<EncoderFunction> = (0..6).map(EncoderFunction::RowSlot).collect();
    encoders.push(EncoderFunction::RowSlotOrSelected { column: 6, fine: true });
    encoders.push(EncoderFunction::RowSlotOrExtra { column: 7, index: 0 });
    full_surface_mapping(0, 8, encoders)
}

/// The mapping of the full surface with the host source (the host's Grid layout, 6 × 6, as
/// zynthian's Grid screen): the cells in pad columns 2-7 (aligned with the strips), pad columns
/// 1 and 8 of their rows off; strips 2-7 the active row's 6 cells, strips 1 and 8 off.
pub fn host_mapping() -> SurfaceMapping {
    let mut encoders = vec![EncoderFunction::None];
    encoders.extend((0..GRID_COLUMNS).map(EncoderFunction::RowSlot));
    encoders.push(EncoderFunction::None);
    full_surface_mapping(1, GRID_COLUMNS, encoders)
}

/// The context buttons of a Mini row (the cells after the grid block, 4 a row).
pub const MINI_BUTTONS: usize = 4;

/// The mapping of the full surface with the host source on an 8-column page (zynthian's Mini
/// pages, a row of 8 cells each, [`MINI_COLUMNS`]): row 1 the page list as on a 6-column page;
/// rows 2-7 up to 6 Mini rows in pad columns 1-8 (cell = row · 8 + column); row 8 pads 1-4 the
/// active row's 4 context buttons (cell = 8 · rows + active row · 4 + k, instead of the
/// sections: Select + PAGE steps them), pads 5-8 nothing; strips 1-8 the active row's 8 cells.
/// The client switches to it while the page is 8 columns wide
/// ([`SurfaceClient::with_columns_mapping`]) and back on a 6-column page.
pub fn host_mini_mapping() -> SurfaceMapping {
    let mut mapping = SurfaceMapping::new(8, 8)
        .page_list_row_at(0, 0, 6)
        .pad(6, 0, PadFunction::PagePrev)
        .pad(7, 0, PadFunction::PageNext)
        .cells_at(0, 1, MINI_COLUMNS, HOST_ROWS)
        .encoders(EncoderKind::Absolute, (0..MINI_COLUMNS).map(EncoderFunction::RowSlot).collect());
    for index in 0..MINI_BUTTONS {
        mapping = mapping.pad(index, 7, PadFunction::RowButton { per_row: MINI_BUTTONS, index });
    }
    styled(mapping)
}

/// The rows of a 4-column host page (zynthian's controller screens, a screen a row): the full
/// surface shows them in grid rows 2-5.
const SCREEN_ROWS: usize = 4;

/// The cells of the active control set on the strips of a 4-column host page: a set of two rows
/// (8 controllers paged) on strips 1-4 (its upper row) and 5-8 (its lower row), a set of one row
/// on strips 1-4.
const SET_STRIPS: usize = 8;

/// The mapping of the full surface with the host source on a 4-column page (zynthian's
/// controller screens, a screen a row of 4 × 4, [`SCREEN_COLUMNS`]): row 1 the page list and row
/// 8 the sections as on a 6-column page; the cells in pad columns 1-4 of rows 2-5 (cell =
/// row · 4 + column), pad columns 5-8 off; the rows of the active control set (the paging
/// window: one or two rows) lit as active, the others a level lower; strips 1-8 the cells of the
/// active set in reading order ([`EncoderFunction::SetSlot`]). The client switches to it while
/// the page is at most 4 columns wide ([`SurfaceClient::with_columns_range_mapping`]).
pub fn host_screens_mapping() -> SurfaceMapping {
    full_surface_cells_mapping(0, SCREEN_COLUMNS, SCREEN_ROWS, set_strips())
}

fn set_strips() -> Vec<EncoderFunction> {
    (0..SET_STRIPS).map(EncoderFunction::SetSlot).collect()
}

/// The full surface: the page list and the previous / next page in grid row 1, `columns` cell
/// columns from pad column `x` in rows 2-7, the sections in row 8; the strips and the encoder.
fn full_surface_mapping(x: usize, columns: usize, encoders: Vec<EncoderFunction>) -> SurfaceMapping {
    full_surface_cells_mapping(x, columns, 6, encoders)
}

fn full_surface_cells_mapping(x: usize, columns: usize, rows: usize, encoders: Vec<EncoderFunction>) -> SurfaceMapping {
    styled(
        SurfaceMapping::new(8, 8)
            .page_list_row_at(0, 0, 6)
            .pad(6, 0, PadFunction::PagePrev)
            .pad(7, 0, PadFunction::PageNext)
            .cells_at(x, 1, columns, rows)
            .section_list_row_at(0, 7, 8)
            .encoders(EncoderKind::Absolute, encoders),
    )
}

/// The JAM's touch strips, the main encoder and its colours for a full surface mapping.
fn styled(mapping: SurfaceMapping) -> SurfaceMapping {
    let mut mapping = mapping.main_encoder(RelativeEncoding::TwosComplement);
    mapping.touch_encoders = true;
    mapping.color_depth = ColorDepth::Palette;
    mapping.ui_colors = UiColors {
        row_active: Some(colors::COLOR_WHITE),
        row_set_a: Some(colors::COLOR_BLUE_LO),
        row_set_b: Some(colors::COLOR_TURQUOISE_LO),
        page_active: Some(colors::COLOR_ORANGE),
        page: Some(colors::COLOR_AMBER_LO),
        navigation: Some(colors::COLOR_GREY),
        selected: Some(colors::COLOR_WHITE),
        no_provider: Some(colors::COLOR_RED_LO),
        incompatible: Some(colors::COLOR_ORANGE),
        black_slot: Some(colors::COLOR_DARK_GREY),
    };
    mapping
}

/// The mapping of the host page strips (the host's Grid layout): strips 2-7 are the 6 cells of
/// the active row; strips 1 and 8 have no function (their LEDs are off); the main encoder steps the
/// rows (not through the mapping: [`SurfaceOrEncoder`]).
pub fn strips_mapping() -> SurfaceMapping {
    let mut encoders = vec![EncoderFunction::None];
    encoders.extend((0..GRID_COLUMNS).map(EncoderFunction::RowSlot));
    encoders.push(EncoderFunction::None);
    strips_with(encoders)
}

/// The mapping of the host page strips on an 8-column page (zynthian's Mini pages): strips 1-8
/// are the active row's 8 cells.
pub fn strips_mini_mapping() -> SurfaceMapping {
    strips_with((0..MINI_COLUMNS).map(EncoderFunction::RowSlot).collect())
}

/// The mapping of the host page strips on a 4-column page (zynthian's controller screens):
/// strips 1-8 the cells of the active control set in reading order, 1-4 its upper row and 5-8
/// its lower row (8 controllers paged), or 1-4 its one row (5-8 dark).
pub fn strips_screens_mapping() -> SurfaceMapping {
    strips_with(set_strips())
}

fn strips_with(encoders: Vec<EncoderFunction>) -> SurfaceMapping {
    let mut mapping = SurfaceMapping::new(8, 8).encoders(EncoderKind::Absolute, encoders).main_encoder(RelativeEncoding::TwosComplement);
    mapping.touch_encoders = true;
    mapping.color_depth = ColorDepth::Palette;
    mapping
}

/// The rows of the host's Grid layout which the full surface shows (grid rows 2-7): the 6 rows
/// of a 6-column page or up to 6 Mini rows of an 8-column page (the host caps them at the show's
/// rows).
const HOST_ROWS: usize = 6;

/// The client of the full surface: its sources in the order of Select + CONTROL, the surface
/// link (the Electra One) in [`mapping`], the host's pages in the Grid layout
/// (`HostPageShow 6/6/6/1/grid`) in mappings of their own ([`host_mapping`] for 6-column pages,
/// [`host_mini_mapping`] for 8-column pages).
fn full_surface_client() -> SharedClient {
    let mapping = mapping();
    let sources: Vec<Box<dyn PageSource>> = vec![Box::new(LinkSource::new(DEFAULT_LINK, mapping.capabilities())), Box::new(HostSource::grid_rows(HOST_ROWS))];
    SurfaceClient::new(mapping, sources)
        .with_source_mapping(HOST_SOURCE, host_mapping())
        .with_columns_mapping(HOST_SOURCE, MINI_COLUMNS, host_mini_mapping())
        .with_columns_range_mapping(HOST_SOURCE, 1..=SCREEN_COLUMNS, host_screens_mapping())
        .into_shared()
}

impl JamSurface {
    pub fn new() -> Self {
        let strips = SurfaceClient::new(strips_mapping(), vec![Box::new(HostSource::grid())])
            .with_columns_mapping(0, MINI_COLUMNS, strips_mini_mapping())
            .with_columns_range_mapping(0, 1..=SCREEN_COLUMNS, strips_screens_mapping())
            .into_shared();
        JamSurface { client: full_surface_client(), strips, active: false, previous: None, pending_text: None, start: 0 }
    }
}

impl Default for JamSurface {
    fn default() -> Self {
        Self::new()
    }
}

fn surface(ctx: &Ctx) -> &JamSurface {
    &jam::ext(ctx).surface
}

fn surface_mut(ctx: &mut Ctx) -> &mut JamSurface {
    &mut jam::ext_mut(ctx).surface
}

/// True while the JAM is the surface.
pub fn is_active(ctx: &Ctx) -> bool {
    surface(ctx).active
}

/// True while the full surface shows the host source (its Grid layout, [`host_mapping`]).
pub fn shows_host(ctx: &Ctx) -> bool {
    is_active(ctx) && surface(ctx).client.borrow().current_source() == HOST_SOURCE
}

/// True while the full surface shows an 8-column page of the host (zynthian's Mini pages,
/// [`host_mini_mapping`]).
pub fn shows_host_mini_page(ctx: &Ctx) -> bool {
    shows_host(ctx) && surface(ctx).client.borrow().page_columns() >= MINI_COLUMNS
}

/// True while the full surface shows a 4-column page of the host (zynthian's controller
/// screens, [`host_screens_mapping`]).
pub fn shows_host_screen_page(ctx: &Ctx) -> bool {
    shows_host(ctx) && is_screen_page(surface(ctx).client.borrow().page_columns())
}

/// True while the host page strips show a 4-column page (strips 1-8 the active set).
pub fn strips_show_screen_page(ctx: &Ctx) -> bool {
    are_strips_active(ctx) && is_screen_page(surface(ctx).strips.borrow().page_columns())
}

/// A page of zynthian's controller screens (4 columns; 0: no page).
fn is_screen_page(columns: usize) -> bool {
    (1..=SCREEN_COLUMNS).contains(&columns)
}

/// True while the host page strips show an 8-column page (strips 1-8).
pub fn strips_show_mini_page(ctx: &Ctx) -> bool {
    are_strips_active(ctx) && surface(ctx).strips.borrow().page_columns() >= MINI_COLUMNS
}

/// True while the host page strips are active (and not the full surface).
pub fn are_strips_active(ctx: &Ctx) -> bool {
    !is_active(ctx) && ctx.modes.active_id_ignore_temporary() == Some(Modes::HostStrips)
}

/// True if the host reports pages (the host page strips are available).
pub fn has_host_pages(ctx: &Ctx) -> bool {
    surface(ctx).strips.borrow().is_attached()
}

/// The client of the host page strips.
pub fn strips_client(ctx: &Ctx) -> SharedClient {
    Rc::clone(&surface(ctx).strips)
}

/// Register the view and the modes (in `init`).
pub fn register(ctx: &mut Ctx) {
    let client = surface(ctx).client.clone();
    ctx.register_view(Views::SurfaceLink, PageSurfaceView::new(client.clone()));
    ctx.register_mode(Modes::SurfaceLink, PageSurfaceMode::new(client));
    ctx.register_mode(Modes::HostStrips, PageSurfaceMode::with_name(strips_client(ctx), "Host Pages"));
    // The touches of the strips (Java binds the no-op command): only for the surface
    for index in 0..8 {
        let id = ContinuousId::get(ContinuousId::Fader1, index);
        let command: SharedTrigger = shared(StripTouchCommand { index });
        if let Some(control) = ctx.surface.continuous_mut(id) {
            control.touch_command = Some(command);
        }
    }
}

/// The polls (ticks of about 30 ms) a notification waits for the source's first model.
const PENDING_POLLS: u32 = 66;

fn state_text_now(ctx: &Ctx) -> String {
    let client = surface(ctx).client.borrow();
    state_text(client.state(), client.provider_name(), client.model().page_name())
}

fn notify_state(ctx: &mut Ctx) {
    let text = state_text_now(ctx);
    ctx.notify(&text);
}

/// Notify the state and notify it again once the source's (new) model changes the text.
fn notify_state_pending(ctx: &mut Ctx) {
    let text = state_text_now(ctx);
    ctx.notify(&text);
    surface_mut(ctx).pending_text = Some((text, PENDING_POLLS));
}

/// The full surface shows its current source while it is on, the strips' client the host's
/// Grid layout while the host page strips are active. Any transition calls it, and the tick:
/// `Shown` changes only when the result changes (one `HostPageShow` on, one off; between the
/// strips and the full surface on the host the off of the one, then the on of the other, see
/// [`poll_clients`]). Without the host's pages the strips fall back to the device parameters.
pub fn sync(ctx: &mut Ctx) {
    let mut strips = are_strips_active(ctx);
    if strips && !has_host_pages(ctx) {
        ctx.set_active_mode(Modes::DeviceParams);
        strips = false;
    }
    let active = is_active(ctx);
    surface(ctx).strips.borrow_mut().set_shown(strips);
    surface(ctx).client.borrow_mut().set_shown(active);
}

/// Poll both clients: the one which does not show first, so that the host gets its
/// `HostPageShow` off before the other's on. The state changes of the full surface's source.
fn poll_clients(ctx: &mut Ctx) -> Vec<LinkState> {
    let (client, strips) = (surface(ctx).client.clone(), surface(ctx).strips.clone());
    if strips.borrow().is_shown() {
        let states = client.borrow_mut().poll(&ctx.model);
        strips.borrow_mut().poll(&ctx.model);
        states
    } else {
        strips.borrow_mut().poll(&ctx.model);
        client.borrow_mut().poll(&ctx.model)
    }
}

/// Shift + CONTROL: the host page strips on the host's first remote control page (zynthian:
/// section 0 is the chain's remote pages, "Chain Controllers"; the host selects the section's
/// first page on its screen and reports it). False without the host's pages.
pub fn show_first_remote_page(ctx: &mut Ctx) -> bool {
    if !has_host_pages(ctx) {
        return false;
    }
    if ctx.modes.active_id_ignore_temporary() != Some(Modes::HostStrips) {
        ctx.set_active_mode(Modes::HostStrips);
    }
    sync(ctx);
    surface(ctx).strips.borrow_mut().send(Input::SectionSelect { section: 0 });
    ctx.notify("Remote Controls");
    true
}

/// Switch the surface on, with the first available source (or the current one without any: it
/// shows "no provider"); from the host page strips with the host source.
pub fn enter(ctx: &mut Ctx) {
    if is_active(ctx) {
        return;
    }
    let from_strips = are_strips_active(ctx);
    let start = {
        let mut client = surface(ctx).client.borrow_mut();
        let index = if from_strips { Some(HOST_SOURCE) } else { client.next_available(None) };
        if let Some(index) = index {
            client.select_source(index);
        }
        client.current_source()
    };
    let previous = (ctx.views.active_id_ignore_temporary(), ctx.modes.active_id());
    let state = surface_mut(ctx);
    state.previous = Some(previous);
    state.active = true;
    state.start = start;
    ctx.set_active_view(Views::SurfaceLink);
    ctx.set_active_mode(Modes::SurfaceLink);
    sync(ctx);
    notify_state_pending(ctx);
}

/// Switch the surface off: back to the view and the mode before (or keep the one which was
/// selected instead); the host page strips show the host's Grid layout again.
pub fn leave(ctx: &mut Ctx) {
    if !is_active(ctx) {
        return;
    }
    let state = surface_mut(ctx);
    state.active = false;
    state.pending_text = None;
    let (view, mode) = state.previous.take().unwrap_or((None, None));
    if ctx.views.active_id_ignore_temporary() == Some(Views::SurfaceLink) {
        ctx.set_active_view(view.unwrap_or(Views::Play));
    }
    if ctx.modes.active_id_ignore_temporary() == Some(Modes::SurfaceLink) {
        ctx.set_active_mode(mode.unwrap_or(Modes::Volume));
    }
    sync(ctx);
}

/// The next available source after the current one, in the order of the sources from the one
/// the surface was switched on with; None after the last.
fn next_source(ctx: &Ctx) -> Option<usize> {
    let client = surface(ctx).client.borrow();
    let count = client.source_count();
    let start = surface(ctx).start;
    let current = client.current_source();
    (1..count).map(|step| (current + step) % count).take_while(|&index| index != start).find(|&index| client.source_state(index) == LinkState::Attached)
}

/// Select + CONTROL: off → the next available source → … → off.
pub fn toggle(ctx: &mut Ctx) {
    if !is_active(ctx) {
        enter(ctx);
        return;
    }
    match next_source(ctx) {
        Some(index) => {
            surface(ctx).client.borrow_mut().select_source(index);
            notify_state_pending(ctx);
        }
        None => {
            leave(ctx);
            ctx.notify("Surface off");
        }
    }
}

/// The tick (in `handle_changes`): the provider's changes, the state, and whether another
/// button took the grid or the strips.
pub fn poll(ctx: &mut Ctx) {
    // A mode button which switched the host page strips on or off
    sync(ctx);
    let states = poll_clients(ctx);
    if !is_active(ctx) {
        // The host's pages went away: the strips fall back (next tick's show is then off)
        sync(ctx);
        return;
    }
    for state in states {
        if state == LinkState::Detached || state == LinkState::Incompatible {
            leave(ctx);
        }
        notify_state(ctx);
    }
    if !is_active(ctx) {
        return;
    }
    // The first model of the source (e.g. the host's title after switching on): notify the new
    // text once
    if let Some((previous, polls)) = surface(ctx).pending_text.clone() {
        let text = state_text_now(ctx);
        if text != previous {
            ctx.notify(&text);
            surface_mut(ctx).pending_text = None;
        } else {
            surface_mut(ctx).pending_text = polls.checked_sub(1).map(|left| (previous, left));
        }
    }
    // Another view or mode button: leave for it
    // (a temporary view, e.g. the Shift view while Shift is held, keeps the surface)
    if ctx.views.active_id_ignore_temporary() != Some(Views::SurfaceLink) || ctx.modes.active_id_ignore_temporary() != Some(Modes::SurfaceLink) {
        leave(ctx);
    }
}

/// The strips of the surface or of the host page strips (in `updateFaders`), `None` if neither
/// mode is active.
pub fn fader_configs(ctx: &Ctx) -> Option<[FaderConfig; 8]> {
    let client = if is_active(ctx) && ctx.modes.is_active(Modes::SurfaceLink) {
        &surface(ctx).client
    } else if are_strips_active(ctx) {
        &surface(ctx).strips
    } else {
        return None;
    };
    let client = client.borrow();
    Some(std::array::from_fn(|index| match (client.encoder_value(index), client.encoder_slot(index).and_then(Slot::switch_state)) {
        // A relative cell (e.g. a Lua widget's knob) has no value: a dot in the middle
        (Some((_, color)), _) if client.encoder_slot_kind(index) == Some(SlotKind::Relative) => FaderConfig::new(FaderConfig::TYPE_DOT, palette_index(ctx, color), 64),
        // A switch (a toggle, a trigger): the whole strip, on full, off a level lower (as its pad)
        (Some((_, color)), Some(on)) => {
            let role = if on { ColorRole::Normal } else { ColorRole::Normal.dimmer() };
            FaderConfig::new(FaderConfig::TYPE_SINGLE, palette_index_for_role(ctx, color, role), 127)
        }
        (Some((value, color)), None) => FaderConfig::new(FaderConfig::TYPE_SINGLE, palette_index(ctx, color), value),
        (None, _) => FaderConfig::new(FaderConfig::TYPE_SINGLE, 0, 0),
    }))
}

/// The touch of a strip.
struct StripTouchCommand {
    index: usize,
}

impl TriggerCommand for StripTouchCommand {
    fn execute(&mut self, ctx: &mut Ctx, event: ButtonEvent, _velocity: i32) {
        if event == ButtonEvent::Long {
            return;
        }
        let client = if is_active(ctx) {
            surface(ctx).client.clone()
        } else if are_strips_active(ctx) {
            surface(ctx).strips.clone()
        } else {
            return;
        };
        // Select + touching strip n: the active row's cell of the strip goes to slot n of the
        // host's remote control page (zynthian-ui remote pages)
        if ctx.surface.is_select_pressed() {
            if event == ButtonEvent::Down {
                ctx.surface.set_trigger_consumed(ButtonId::Select);
                let name = client.borrow_mut().assign_encoder_cell(self.index, self.index as i32);
                if let Some(name) = name {
                    let what = if name.is_empty() { "-".to_string() } else { name };
                    ctx.notify(&format!("Remote {}: {what}", self.index + 1));
                }
            }
            return;
        }
        client.borrow_mut().on_encoder_touch(self.index, event == ButtonEvent::Down);
    }
}

/// What a button does on the surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceButton {
    PagePrev,
    PageNext,
    RowUp,
    RowDown,
    Reset,
    /// The previous / next value of the selected slot (e.g. an envelope's handle).
    ValuePrev,
    ValueNext,
}

/// A button command which does something else on the surface (and on the host page strips).
pub struct SurfaceOr<C: TriggerCommand> {
    inner: C,
    button: SurfaceButton,
    /// The previous (-1) / next (+1) control set (with Select the row) on the host page strips.
    strips_step: Option<i32>,
}

impl<C: TriggerCommand> SurfaceOr<C> {
    pub fn new(inner: C, button: SurfaceButton) -> Self {
        SurfaceOr { inner, button, strips_step: None }
    }

    /// On the host page strips: the previous (-1) / next (+1) control set, at the end of a page
    /// the page; with Select the row. Shift keeps the inner command (e.g. metronome / loop).
    pub fn with_strips_step(mut self, step: i32) -> Self {
        self.strips_step = Some(step);
        self
    }
}

impl<C: TriggerCommand> TriggerCommand for SurfaceOr<C> {
    fn execute(&mut self, ctx: &mut Ctx, event: ButtonEvent, velocity: i32) {
        if let Some(step) = self.strips_step.filter(|_| are_strips_active(ctx) && !ctx.surface.is_shift_pressed()) {
            if event != ButtonEvent::Down {
                return;
            }
            let client = surface(ctx).strips.clone();
            if ctx.surface.is_select_pressed() {
                ctx.surface.set_trigger_consumed(ButtonId::Select);
                client.borrow_mut().step_row(step);
            } else {
                client.borrow_mut().step_set_or_page(step);
            }
            return;
        }
        if !is_active(ctx) {
            self.inner.execute(ctx, event, velocity);
            return;
        }
        if event != ButtonEvent::Down {
            return;
        }
        // Select + PAGE LEFT / RIGHT on the host's full surface: the previous / next section (an
        // 8-column page has the context buttons in the section row)
        if matches!(self.button, SurfaceButton::PagePrev | SurfaceButton::PageNext) && ctx.surface.is_select_pressed() && shows_host(ctx) {
            ctx.surface.set_trigger_consumed(ButtonId::Select);
            surface(ctx).client.borrow_mut().step_section(if self.button == SurfaceButton::PageNext { 1 } else { -1 });
            return;
        }
        let client = surface(ctx).client.clone();
        let mut client = client.borrow_mut();
        match self.button {
            SurfaceButton::PagePrev => client.send(crate::framework::surface_link::Input::PagePrev),
            SurfaceButton::PageNext => client.send(crate::framework::surface_link::Input::PageNext),
            SurfaceButton::RowUp => client.step_row(-1),
            SurfaceButton::RowDown => client.step_row(1),
            SurfaceButton::Reset => client.send(crate::framework::surface_link::Input::SelectedReset),
            SurfaceButton::ValuePrev => client.step_value(-1),
            SurfaceButton::ValueNext => client.step_value(1),
        }
    }
}

/// The main encoder: on the surface the selected slot (with Shift fine), with the host source a
/// plain turn steps the rows as on the strips; on the host page strips a plain turn steps
/// the rows (at the ends of a page the page, as PAGE LEFT/RIGHT); otherwise (and with Shift,
/// Select or a temporary encoder mode, e.g. Perform held) the encoder modes.
pub struct SurfaceOrEncoder<C: ContinuousCommand> {
    inner: C,
}

impl<C: ContinuousCommand> SurfaceOrEncoder<C> {
    pub fn new(inner: C) -> Self {
        SurfaceOrEncoder { inner }
    }
}

impl<C: ContinuousCommand> ContinuousCommand for SurfaceOrEncoder<C> {
    fn execute(&mut self, ctx: &mut Ctx, value: i32) {
        if are_strips_active(ctx) && strips_take_the_encoder(ctx) {
            let delta = ctx.model.value_changer().decode(value);
            surface(ctx).strips.borrow_mut().step_set_or_page(delta.signum());
            return;
        }
        if !is_active(ctx) {
            self.inner.execute(ctx, value);
            return;
        }
        let fine = ctx.surface.is_shift_pressed();
        let client = surface(ctx).client.clone();
        // While browsing the encoder belongs to the browser (BROWSE takes it over)
        if is_browsing(ctx) {
            self.inner.execute(ctx, value);
            return;
        }
        // The host source (the Grid layout): a plain turn steps the rows as on the strips
        if !fine && shows_host(ctx) {
            let delta = ctx.model.value_changer().decode(value);
            client.borrow_mut().step_set_or_page(delta.signum());
            return;
        }
        client.borrow_mut().on_main_encoder(value, fine);
        if fine {
            ctx.surface.set_trigger_consumed(ButtonId::Shift);
        }
    }
}

/// True if a turn of the main encoder steps the rows of the host page strips: no Shift, no
/// Select, no temporary encoder mode (Tempo, Swing, Perform, ...) and no open browser, which
/// take it.
pub fn strips_take_the_encoder(ctx: &Ctx) -> bool {
    !ctx.surface.is_shift_pressed()
        && !ctx.surface.is_select_pressed()
        && jam::encoder_manager(ctx).borrow().temporary_encoder_mode().is_none()
        && !is_browsing(ctx)
}

/// True while the browser is open (BROWSE): the main encoder selects in it.
fn is_browsing(ctx: &Ctx) -> bool {
    ctx.model.browser().is_some_and(|b| b.is_active())
}

/// Keep the surface client reachable for the tests.
pub fn client(ctx: &Ctx) -> SharedClient {
    Rc::clone(&surface(ctx).client)
}
