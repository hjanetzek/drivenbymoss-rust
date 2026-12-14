// Copyright (c) 2026 Hannes Janetzek
// Licensed under LGPLv3 - http://www.gnu.org/licenses/lgpl-3.0.txt

//! The host's pages in its Grid layout on the Maschine Mk2's parameters mode (not part of Java,
//! doc/HOST_PAGE_PLAN.md §5.2): while the host has pages (`hostPages`), `Modes::DeviceParams`
//! ([`super::parameters_mode::MaschineParametersMode`]) drives a page surface client on the host
//! source in the Grid layout (rows of 6 cells, one control set per row, [`HostSource::grid`])
//! instead of the device parameters. Without them (Bitwig) the mode is as in Java.
//!
//! - **Encoders 2-7:** the 6 cells of the host's active row (a turn is `HostPageCellTurn` by the
//!   detents, Shift fine; a touch `HostPageCellTouch`). Encoders 1 and 8 have no function
//!   ([`mapping`]).
//! - **Main encoder, ◂ ▸:** the previous / next row; at the first / last row of a page the
//!   previous page's last row / the next page (`step_set_or_page`). Shift + ◂ ▸: the page.
//! - **Displays:** above encoders 2-7 the names (the host's selected cell marked with `>`) and
//!   the value texts of the cells; the columns of encoders 1 and 8 the page and row names and
//!   their positions.
//! - [`sync`] keeps `HostPageShow` on while the parameters mode is active.

use super::{shorten_and_fix_ascii, with_display, MAIN_ENCODER};
use crate::framework::ctx::Ctx;
use crate::framework::ids::Modes;
use crate::framework::page_surface::client::{EncoderFunction, EncoderKind, SharedClient, SurfaceClient, SurfaceMapping};
use crate::framework::page_surface::host::{HostSource, GRID_COLUMNS};
use crate::framework::page_surface::Input;
use crate::framework::value_changer::RelativeEncoding;

/// The mapping of the Mk2's 8 encoders: 2-7 the cells of the active row, 1 and 8 nothing.
pub fn mapping() -> SurfaceMapping {
    let mut encoders = vec![EncoderFunction::None];
    encoders.extend((0..GRID_COLUMNS).map(EncoderFunction::RowSlot));
    encoders.push(EncoderFunction::None);
    let mut mapping = SurfaceMapping::new(0, 0).encoders(EncoderKind::Relative(RelativeEncoding::TwosComplement), encoders).main_encoder(RelativeEncoding::TwosComplement);
    mapping.touch_encoders = true;
    mapping
}

/// A client on the host source in the Grid layout.
pub fn client() -> SharedClient {
    SurfaceClient::shared(mapping(), vec![Box::new(HostSource::grid())])
}

/// The tick: `HostPageShow` on while the parameters mode is active (also under a temporary
/// mode, e.g. the browser) and the host has pages; then the client's poll (it sends the input and
/// applies the host's reports).
pub fn sync(ctx: &mut Ctx, client: &SharedClient) {
    let active = ctx.modes.active_id_ignore_temporary() == Some(Modes::DeviceParams) && client.borrow().is_attached();
    client.borrow_mut().set_shown(active);
    client.borrow_mut().poll(&ctx.model);
}

/// The host's pages on the encoders and the displays (the parameters mode's binding while the
/// host has pages).
pub struct HostGrid {
    client: SharedClient,
}

impl HostGrid {
    pub fn new(client: SharedClient) -> Self {
        HostGrid { client }
    }

    /// True while the host has pages: the parameters mode is the host grid.
    pub fn is_active(&self) -> bool {
        self.client.borrow().is_attached()
    }

    pub fn client(&self) -> &SharedClient {
        &self.client
    }

    /// The texts of the display: 8 columns of (line 1, line 2). The columns of the encoders with
    /// a cell show the cell; the others (1 and 8) the page and row names, then their positions.
    pub fn display_cells(&self) -> Vec<(String, String)> {
        let client = self.client.borrow();
        let model = client.model();
        let position = |label: &str, index: usize, count: usize| if count == 0 { String::new() } else { format!("{label}{}/{count}", index + 1) };
        let row = model.active_set.unwrap_or(model.active_row);
        let row_name = model.sets.get(row).map(|s| s.name.as_str()).unwrap_or("");
        let mut infos = [
            (shorten_and_fix_ascii(model.page_name(), 6), shorten_and_fix_ascii(row_name, 6)),
            (position("P", model.page, model.pages.len()), position("R", row, model.sets.len().max(if model.pages.is_empty() { 0 } else { model.rows }))),
        ]
        .into_iter();
        (0..client.mapping().encoders.len())
            .map(|index| match client.encoder_column(index) {
                Some(column) => match model.slot_id(model.active_row, column).and_then(|id| model.slot(id).map(|slot| (id, slot))) {
                    // A relative cell (a Lua widget's knob) has no value text: its name only
                    Some((id, slot)) if slot.kind != crate::framework::page_surface::SlotKind::Empty && slot.enabled => {
                        let name = shorten_and_fix_ascii(&slot.name, 6);
                        let name = if model.selected_slot == Some(id) { format!(">{name}") } else { name };
                        (name, shorten_and_fix_ascii(&slot.value_text, 6))
                    }
                    _ => (String::new(), String::new()),
                },
                None => infos.next().unwrap_or_default(),
            })
            .collect()
    }
}

impl HostGrid {
    pub fn on_knob_value(&mut self, ctx: &mut Ctx, index: usize, value: i32) {
        if index == MAIN_ENCODER {
            let delta = ctx.model.value_changer().decode(value);
            self.client.borrow_mut().step_set_or_page(delta.signum());
            return;
        }
        let fine = ctx.surface.is_shift_pressed();
        let now = ctx.host.now();
        self.client.borrow_mut().on_encoder(index, value, fine, now);
    }

    pub fn on_knob_touch(&mut self, index: usize, is_touched: bool) {
        // 8 is the main encoder's touch
        if index < 8 {
            self.client.borrow_mut().on_encoder_touch(index, is_touched);
        }
    }

    pub fn update_display(&mut self, ctx: &mut Ctx) {
        let cells = self.display_cells();
        with_display(ctx, |d| {
            d.clear();
            for (i, (top, bottom)) in cells.iter().enumerate() {
                d.set_cell(0, i, top).set_cell(1, i, bottom);
            }
            d.all_done();
        });
    }

    pub fn selected_item_name(&self) -> Option<String> {
        let client = self.client.borrow();
        client.is_attached().then(|| client.model().page_name().to_string())
    }

    pub fn select_previous_item(&mut self) {
        self.client.borrow_mut().step_set_or_page(-1);
    }

    pub fn select_next_item(&mut self) {
        self.client.borrow_mut().step_set_or_page(1);
    }

    pub fn select_previous_item_page(&mut self) {
        self.client.borrow_mut().send(Input::PagePrev);
    }

    pub fn select_next_item_page(&mut self) {
        self.client.borrow_mut().send(Input::PageNext);
    }

    pub fn has_previous_item(&self) -> bool {
        let client = self.client.borrow();
        let model = client.model();
        model.page > 0 || model.active_set.is_some_and(|set| set > 0)
    }

    pub fn has_next_item(&self) -> bool {
        let client = self.client.borrow();
        let model = client.model();
        model.page + 1 < model.pages.len() || model.active_set.is_some_and(|set| set + 1 < model.sets.len())
    }

    pub fn has_previous_item_page(&self) -> bool {
        self.client.borrow().model().page > 0
    }

    pub fn has_next_item_page(&self) -> bool {
        let client = self.client.borrow();
        client.model().page + 1 < client.model().pages.len()
    }
}
