// Copyright (c) 2026 Hannes Janetzek
// Licensed under LGPLv3 - http://www.gnu.org/licenses/lgpl-3.0.txt

//! The host's parameter pages on the Maschine JAM (doc/HOST_PAGE_PLAN.md): the host reports its
//! pages in zynthian's Grid layout (`/hostpage/…`, rows of 6 cells), the JAM shows them in its
//! layout (the page list in row 1, the cells in rows 2-7 and pad columns 2-7, the sections in
//! row 8, strips 2-7 on the active row) and sends its
//! input as typed `hostpage …` commands. The selection is the host's: the JAM shows what is
//! reported, and a selecting input is only a command.

use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use drivenbymoss::app::App;
use drivenbymoss::backend::{BackendCall, RecordedCalls, RecordingBackend};
use drivenbymoss::controller::maschine::jam::surface_link as jam_surface;
use drivenbymoss::framework::ctx::Ctx;
use drivenbymoss::framework::ids::{Modes, Views};
use drivenbymoss::framework::color::ColorRole;
use drivenbymoss::framework::page_surface::view::{palette_index, palette_index_for_role};
use drivenbymoss::framework::page_surface::{LinkState, Rgb, SlotKind};
use drivenbymoss::protocol::{Cmd, HostPageLayout, PageEnd, Resolution, TurnUnit};

const J_IN: i32 = 13;
const J_OUT: i32 = 15;

const JAM_SELECT: u8 = 50;
const JAM_KNOB_TURN: u8 = 57;
const JAM_KNOB_PUSH: u8 = 58;
const JAM_NAV_UP: u8 = 41;
const JAM_NAV_DOWN: u8 = 42;
const JAM_NAV_LEFT: u8 = 43;
const JAM_NAV_RIGHT: u8 = 44;
const JAM_RIGHT: u8 = 93;
const JAM_FADER1: u8 = 8;
const JAM_FADER_TOUCH1: u8 = 20;

fn config_dir(name: &str) -> String {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let count = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("dbm-test-host-page-{name}-{}-{count}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("DrivenByMoss4Reaper.config"), "CONTROLLER_INSTANCE0=de.mossgrabers.reaper.controller.ni.maschine.jam.MaschineJamControllerInstance\n").unwrap();
    dir.to_str().unwrap().to_string()
}

struct Rig {
    app: App,
    backend: Rc<RecordingBackend>,
    time: u64,
}

impl Rig {
    /// The JAM on a binary host which handles all commands (with them the host pages).
    fn new(host_pages: bool) -> Self {
        let backend = Rc::new(RecordingBackend { inputs: vec![(J_IN, "Maschine Jam - 1".into())], outputs: vec![(J_OUT, "Maschine Jam - 1".into())], ..Default::default() });
        if host_pages {
            *backend.handled.borrow_mut() = Some(Vec::new());
        }
        let mut app = App::new(backend.clone(), &config_dir(if host_pages { "with" } else { "without" }), 7, 22);
        app.start_infrastructure();
        app.update_model("track/count 1\ntrack/0/exists 1\ntrack/0/name Synth\ntrack/0/select 1\n");
        let mut rig = Rig { app, backend, time: 0 };
        rig.advance(1100);
        rig
    }

    fn advance(&mut self, ms: u64) {
        let end = self.time + ms;
        while self.time < end {
            self.time = (self.time + 30).min(end);
            self.app.set_time_ms(self.time);
            self.app.tick();
        }
    }

    fn ctx(&mut self) -> &mut Ctx {
        self.app.instance_ctx(0).unwrap()
    }

    fn cc(&mut self, control: u8, value: u8) {
        self.app.on_midi_event(J_IN, &[0xB0, control, value]);
    }

    fn press(&mut self, control: u8) {
        self.cc(control, 127);
        self.cc(control, 0);
    }

    fn pad(&mut self, x: u8, y: u8) {
        let note = 36 + (7 - y) * 8 + x;
        self.app.on_midi_event(J_IN, &[0x90, note, 127]);
        self.app.on_midi_event(J_IN, &[0x80, note, 0]);
    }

    fn pad_color(&mut self, x: i32, y: i32) -> i32 {
        let note = 36 + (7 - y) * 8 + x;
        self.ctx().surface.grid_ref().light_info(note).color
    }

    fn select_control(&mut self) {
        self.cc(JAM_SELECT, 127);
        self.press(JAM_CONTROL);
        self.cc(JAM_SELECT, 0);
        self.advance(30);
    }

    fn commands(&self) -> Vec<BackendCall> {
        self.backend.take_calls()
    }

    /// The host page commands since the last call.
    fn host_commands(&self) -> Vec<String> {
        let calls = self.backend.take_calls();
        calls.commands().filter(|c| matches!(c.id() as u16 >> 8, 0x8C)).map(|c| format!("{c:?}")).collect()
    }
}

fn cmd_text(cmd: Cmd) -> String {
    format!("{cmd:?}")
}

#[test]
fn without_the_feature_there_is_no_host_source() {
    let mut rig = Rig::new(false);
    let client = jam_surface::client(rig.ctx());
    assert_eq!(client.borrow().source_state(1), LinkState::Missing);
    // Select + CONTROL with no source at all: the surface with the cross (as before)
    rig.select_control();
    assert!(jam_surface::is_active(rig.ctx()));
    assert_eq!(client.borrow().current_source(), 0);
    assert!(rig.host_commands().is_empty());
}

#[test]
fn shows_the_host_page_and_sends_the_input() {
    let mut rig = Rig::new(true);
    let client = jam_surface::client(rig.ctx());
    assert_eq!(client.borrow().source_state(1), LinkState::Attached);
    rig.commands();

    // Select + CONTROL: the Electra is not there, so the host's pages in the Grid layout (6 × 6)
    rig.select_control();
    assert!(rig.ctx().views.is_active(Views::SurfaceLink));
    assert_eq!(client.borrow().current_source(), 1);
    assert!(jam_surface::shows_host(rig.ctx()));
    assert_eq!(rig.host_commands(), [show(true)]);

    // The host's dump (page 0 of 2, row 1: the set Helm 1, the cell Wave selected)
    rig.app.update_model(&grid_report(1, 0, 1));
    rig.advance(60);
    assert_eq!(client.borrow().provider_name(), "Host · Synth");
    assert!(rig.app.take_notifications().contains("Surface: Host"));
    let model = client.borrow().model().clone();
    assert_eq!((model.columns, model.rows, model.slots.len()), (6, 3, 18));
    assert_eq!((model.slots[6].kind, model.slots[6].name.as_str(), model.slots[6].value_text.as_str()), (SlotKind::List, "Wave", "Saw"));
    assert_eq!((model.slots[2].kind, model.slots[3].kind), (SlotKind::Pad, SlotKind::Pad));
    assert_eq!((model.active_set, model.active_row, model.selected_slot, model.active_section), (Some(1), 1, Some(6), Some(1)));
    assert_eq!(model.slots[4].kind, SlotKind::Empty);

    // The grid: the page list in row 1 (2 pages, the first orange; a next page, no previous),
    // the cells in rows 2-7 in pad columns 2-7 (columns 1 and 8 off), the sections in row 8
    use drivenbymoss::controller::maschine::core::colors::{COLOR_AMBER_LO, COLOR_ORANGE};
    assert_eq!(rig.pad_color(0, 0), COLOR_ORANGE);
    assert_eq!(rig.pad_color(1, 0), COLOR_AMBER_LO);
    assert_eq!(rig.pad_color(2, 0), 0);
    assert_eq!(rig.pad_color(6, 0), 0);
    assert_ne!(rig.pad_color(7, 0), 0);
    let orange = palette_index(rig.ctx(), Rgb::new(255, 80, 0));
    // The active row (set Helm 1) at full level, the other rows one level lower (NI's palette)
    assert_eq!(rig.pad_color(2, 2), orange, "Transpose: row 1, column 1");
    assert_eq!(rig.pad_color(6, 2), orange, "Resonance: row 1, column 5");
    assert_ne!(rig.pad_color(1, 1), 0, "Level: row 0, column 0");
    assert_ne!(rig.pad_color(1, 3), 0, "Style: row 2, column 0");
    assert_ne!(rig.pad_color(1, 3), orange, "outside the active set: dimmer");
    assert_eq!(rig.pad_color(5, 1), 0, "the empty cell 4");
    assert_eq!(rig.pad_color(1, 4), 0, "row 3 has no page");
    for y in 1..7 {
        assert_eq!((rig.pad_color(0, y), rig.pad_color(7, y)), (0, 0), "pad columns 1 and 8 are off");
    }
    assert_eq!(rig.pad_color(1, 7), orange, "the active section");
    assert_ne!(rig.pad_color(0, 7), 0);
    assert_eq!(rig.pad_color(2, 7), 0);

    // Strips 2-7: the 6 cells of the active row (cells 6-11), 1 and 8 dark
    let strips = jam_surface::fader_configs(rig.ctx()).unwrap();
    assert_eq!(strips.iter().map(|s| s.value).collect::<Vec<_>>(), [0, 64, 64, 64, 89, 32, 38, 0]);
    assert_eq!((strips[0].color, strips[7].color), (0, 0));

    // Strip 7 turns Resonance (column 5) by the travel; its touch touches it; strips 1 and 8:
    // nothing
    rig.cc(JAM_FADER_TOUCH1 + 6, 127);
    rig.cc(JAM_FADER1 + 6, 60);
    rig.cc(JAM_FADER1 + 6, 64);
    rig.cc(JAM_FADER_TOUCH1 + 6, 0);
    for strip in [0, 7] {
        rig.cc(JAM_FADER_TOUCH1 + strip, 127);
        rig.cc(JAM_FADER1 + strip, 30);
        rig.cc(JAM_FADER1 + strip, 40);
        rig.cc(JAM_FADER_TOUCH1 + strip, 0);
    }
    rig.advance(30);
    assert_eq!(
        rig.host_commands(),
        [
            cmd_text(Cmd::HostPageCellTouch { cell: 11, epoch: 1, value: true }),
            cmd_text(Cmd::HostPageCellTurn { cell: 11, epoch: 1, unit: TurnUnit::Travel, resolution: Resolution::Normal, delta: 4 }),
            cmd_text(Cmd::HostPageCellTouch { cell: 11, epoch: 1, value: false }),
        ]
    );

    // The main encoder steps the rows (the host's sets); its push resets the selected cell (Wave)
    rig.encoder(1);
    rig.encoder(-1);
    rig.press(JAM_KNOB_PUSH);
    rig.advance(30);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSet { set: 2 }), cmd_text(Cmd::HostPageSet { set: 0 }), cmd_text(Cmd::HostPageCellReset { cell: 6, epoch: 1 })]);

    // Selecting input is only a command: the model keeps the host's selection. The pads of
    // columns 2-7 are the cells row × 6 + column; columns 1 and 8 nothing
    rig.pad(2, 2);
    rig.pad(0, 2);
    rig.pad(7, 2);
    rig.pad(6, 1);
    rig.press(JAM_NAV_DOWN);
    rig.press(JAM_NAV_LEFT);
    rig.press(JAM_NAV_RIGHT);
    rig.pad(0, 7);
    rig.pad(1, 0);
    rig.press(JAM_RIGHT);
    rig.advance(30);
    assert_eq!(
        rig.host_commands(),
        [
            cmd_text(Cmd::HostPageCellPress { cell: 7, epoch: 1, value: true }),
            cmd_text(Cmd::HostPageCellPress { cell: 7, epoch: 1, value: false }),
            cmd_text(Cmd::HostPageCellPress { cell: 5, epoch: 1, value: true }),
            cmd_text(Cmd::HostPageCellPress { cell: 5, epoch: 1, value: false }),
            cmd_text(Cmd::HostPageRow { row: 2 }),
            cmd_text(Cmd::HostPageSet { set: 0 }),
            cmd_text(Cmd::HostPageSet { set: 2 }),
            cmd_text(Cmd::HostPageSection { section: 0 }),
            cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 1 }),
            cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 1 }),
        ]
    );
    let model = client.borrow().model().clone();
    assert_eq!((model.active_set, model.active_row, model.selected_slot), (Some(1), 1, Some(6)));

    // The host applies a selection (its screen, or the JAM's press) and reports it: the JAM follows
    rig.app.update_model("hostpage/set/selected 0\nhostpage/section/selected 0\nhostpage/row 0\nhostpage/cell/selected 0\n");
    rig.advance(30);
    let model = client.borrow().model().clone();
    assert_eq!((model.active_set, model.active_row, model.selected_slot), (Some(0), 0, Some(0)));
    assert_ne!(rig.pad_color(2, 2), orange, "Helm 1 is no longer the active set");
    let strips = jam_surface::fader_configs(rig.ctx()).unwrap();
    assert_eq!(strips[1].value, 114, "the strips on row 0: Level 0.9");
    // UP at the first row: nothing; the main encoder back at the first row of the first page:
    // nothing
    rig.press(JAM_NAV_UP);
    rig.encoder(-1);
    assert!(rig.host_commands().is_empty());

    // A value change of the host: the strip follows
    rig.app.update_model("hostpage/cell/1/value 0.25\nhostpage/cell/1/text R 50\n");
    rig.advance(30);
    assert_eq!(jam_surface::fader_configs(rig.ctx()).unwrap()[2].value, 32);
    assert_eq!(client.borrow().model().slots[1].value_text, "R 50");

    // At the last row of the page the encoder reaches the next page; at the first row of the
    // next page the previous page's last row. A new epoch (another chain): the commands carry it
    rig.app.update_model(&grid_report(2, 0, 2));
    rig.advance(30);
    rig.encoder(1);
    rig.app.update_model(&grid_report(2, 1, 0));
    rig.advance(30);
    rig.encoder(-1);
    rig.cc(JAM_FADER_TOUCH1 + 1, 127);
    rig.cc(JAM_FADER1 + 1, 64);
    rig.cc(JAM_FADER1 + 1, 63);
    rig.cc(JAM_FADER_TOUCH1 + 1, 0);
    rig.advance(30);
    let commands: Vec<String> = rig.host_commands().into_iter().filter(|c| !c.contains("Touch")).collect();
    assert_eq!(
        commands,
        [
            cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 1 }),
            cmd_text(Cmd::HostPagePage { end: PageEnd::Last, page: 0 }),
            cmd_text(Cmd::HostPageCellTurn { cell: 0, epoch: 2, unit: TurnUnit::Travel, resolution: Resolution::Normal, delta: -1 }),
        ]
    );
    // Shift + the main encoder: the selected cell (Level), fine
    rig.app.on_midi_event(J_IN, &SHIFT_DOWN);
    rig.encoder(1);
    rig.app.on_midi_event(J_IN, &SHIFT_UP);
    rig.advance(30);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageCellTurn { cell: 0, epoch: 2, unit: TurnUnit::Detent, resolution: Resolution::Fine, delta: 1 })]);
    // A short Shift used with the encoder is no tap: no Shift view after the release
    assert!(!rig.ctx().views.is_active(Views::Shift));

    // Select + CONTROL again: no further source, off; the host is told
    rig.select_control();
    assert!(!jam_surface::is_active(rig.ctx()));
    assert_eq!(rig.host_commands(), [show(false)]);
}

#[test]
fn a_track_change_keeps_the_host_page() {
    // Another track (in zynthian: another chain, from the group buttons or zynthian's screen)
    // changes the host's page; it must not recall the track's play view and leave the surface
    let mut rig = Rig::new(true);
    rig.app.update_model("track/count 4\ntrack/1/exists 1\ntrack/1/name Drums\ntrack/2/exists 1\ntrack/2/name Bass\ntrack/3/exists 1\ntrack/3/name Keys\n");
    rig.advance(60);
    rig.select_control();
    rig.app.update_model(&grid_report(1, 0, 1));
    rig.advance(60);
    assert!(jam_surface::is_active(rig.ctx()));
    rig.commands();

    rig.app.update_model("track/0/select 0\ntrack/2/select 1\n");
    rig.advance(60);
    assert!(jam_surface::is_active(rig.ctx()));
    assert!(rig.ctx().views.is_active(Views::SurfaceLink));
    assert!(!rig.host_commands().contains(&show(false)));
}

#[test]
fn the_notification_shows_the_new_title_after_switching_on() {
    let mut rig = Rig::new(true);
    rig.select_control();
    rig.app.update_model(&grid_report(1, 0, 1));
    rig.advance(60);
    assert!(rig.app.take_notifications().contains("Surface: Host · Synth"));
    // Off, another chain in the host, on again: the client still has the old title at first
    rig.select_control();
    assert!(!jam_surface::is_active(rig.ctx()));
    rig.select_control();
    rig.app.take_notifications();
    rig.app.update_model(&(grid_report(2, 0, 1) + "hostpage/title Host · Bass\n"));
    rig.advance(60);
    let notifications = rig.app.take_notifications();
    assert!(notifications.contains("Surface: Host · Bass"), "{notifications}");
    // Only once: a later page change is no reason for another notification
    rig.app.update_model("hostpage/page/selected 1\n");
    rig.advance(90);
    assert!(!rig.app.take_notifications().contains("Surface:"));
}

#[test]
fn select_and_a_strip_touch_assign_a_cell_to_a_remote_slot() {
    let mut rig = Rig::new(true);
    rig.select_control();
    rig.app.update_model(&grid_report(1, 0, 1));
    rig.advance(60);
    rig.app.take_notifications();
    rig.commands();

    // Select held, strips 2 and 4 touched: the active row's (row 1) cells 6 and 8 go to the
    // remote slots 1 and 3; strip 1 has no cell; no touch of the cells
    rig.cc(JAM_SELECT, 127);
    for strip in [1, 3, 0] {
        rig.cc(JAM_FADER_TOUCH1 + strip, 127);
        rig.cc(JAM_FADER_TOUCH1 + strip, 0);
    }
    rig.cc(JAM_SELECT, 0);
    rig.advance(30);
    assert_eq!(
        rig.host_commands(),
        [cmd_text(Cmd::HostPageCellAssign { cell: 6, epoch: 1, slot: 1 }), cmd_text(Cmd::HostPageCellAssign { cell: 8, epoch: 1, slot: 3 })]
    );
    let notifications = rig.app.take_notifications();
    assert!(notifications.contains("Remote 2: Wave") && notifications.contains("Remote 4: Tune"), "{notifications}");
    // Still the surface (Select alone did nothing else)
    assert!(jam_surface::is_active(rig.ctx()));

    // Without Select a strip touch is a touch again (no assignment)
    rig.cc(JAM_FADER_TOUCH1, 127);
    rig.cc(JAM_FADER_TOUCH1, 0);
    rig.advance(30);
    assert!(!rig.host_commands().iter().any(|c| c.contains("HostPageCellAssign")));
}

// ------------------------------------------------------------------------------------------
// The host page strips (CONTROL's second slot with host pages, doc/HOST_PAGE_PLAN.md §5.1)

const JAM_CONTROL: u8 = 39;
const JAM_LEVEL: u8 = 37;
const JAM_PAD_MODE: u8 = 32;
const JAM_SCENE1: u8 = 80;
const JAM_LEFT: u8 = 92;

/// The show of the full surface on the host: the Grid layout, up to 6 rows (of 6 cells, or
/// Mini rows of 8).
fn show(on: bool) -> String {
    cmd_text(Cmd::HostPageShow { columns: 6, rows: 6, encoders: 6, rows_per_set: 1, layout: HostPageLayout::Grid, value: on })
}

/// The show of the host page strips: the Grid layout, one row of 6 cells.
fn grid_show(on: bool) -> String {
    cmd_text(Cmd::HostPageShow { columns: 6, rows: 1, encoders: 6, rows_per_set: 1, layout: HostPageLayout::Grid, value: on })
}

/// A page as zynthian's Grid layout would report it: rows of 6 cells, one control set per row;
/// 2 pages, this one with 3 rows (Mixer: 4 cells; Helm 1: 6; Helm 2: 1).
fn grid_report(epoch: i32, page: i32, row: i32) -> String {
    let mut lines = vec![
        format!("hostpage/epoch {epoch}"),
        "hostpage/exists 1".into(),
        "hostpage/title Host · Synth".into(),
        "hostpage/columns 6".into(),
        "hostpage/rows 3".into(),
        "hostpage/page/count 2".into(),
        "hostpage/page/0/name Chain".into(),
        "hostpage/page/1/name Helm".into(),
        format!("hostpage/page/selected {page}"),
        "hostpage/section/count 2".into(),
        "hostpage/section/0/name Chain".into(),
        "hostpage/section/0/color 200 200 200".into(),
        "hostpage/section/1/name Helm".into(),
        "hostpage/section/1/color 255 80 0".into(),
        "hostpage/set/count 3".into(),
    ];
    for (s, (name, section)) in [("Mixer", 0), ("Helm 1", 1), ("Helm 2", 1)].iter().enumerate() {
        lines.push(format!("hostpage/set/{s}/name {name}"));
        lines.push(format!("hostpage/set/{s}/section {section}"));
        lines.push(format!("hostpage/set/{s}/color {}", if *section == 0 { "200 200 200" } else { "255 80 0" }));
    }
    let cells: [(usize, i32, &str, f64, &str); 11] = [
        (0, 1, "Level", 0.9, "-6.0 dB"),
        (1, 1, "Balance", 0.5, "C"),
        (2, 3, "Mute", 0.0, "Off"),
        (3, 4, "Panic", 0.0, "Fire"),
        (6, 2, "Wave", 0.5, "Saw"),
        (7, 1, "Transpose", 0.5, "0 st"),
        (8, 1, "Tune", 0.5, "+0 ct"),
        (9, 1, "Volume", 0.7, "70 %"),
        (10, 1, "Cutoff", 0.25, "2.00 kHz"),
        (11, 1, "Resonance", 0.3, "30 %"),
        (12, 2, "Style", 0.0, "12 dB"),
    ];
    for (cell, kind, name, value, text) in cells {
        let set = cell / 6;
        let color = if set == 0 { "200 200 200" } else { "255 80 0" };
        lines.extend([
            format!("hostpage/cell/{cell}/kind {kind}"),
            format!("hostpage/cell/{cell}/name {name}"),
            format!("hostpage/cell/{cell}/color {color}"),
            format!("hostpage/cell/{cell}/value {value}"),
            format!("hostpage/cell/{cell}/text {text}"),
            format!("hostpage/cell/{cell}/enabled 1"),
            format!("hostpage/cell/{cell}/set {set}"),
        ]);
    }
    lines.push(format!("hostpage/set/selected {row}"));
    lines.push(format!("hostpage/section/selected {}", if row == 0 { 0 } else { 1 }));
    lines.push(format!("hostpage/row {row}"));
    lines.push(format!("hostpage/cell/selected {}", row * 6));
    lines.join("\n") + "\n"
}

/// The `HostPageShow` commands since the last call.
fn shows(rig: &Rig) -> Vec<String> {
    rig.host_commands().into_iter().filter(|c| c.contains("HostPageShow")).collect()
}

/// The notes which the core sent to the host's note input.
fn notes(calls: &[BackendCall]) -> Vec<(i32, i32)> {
    calls
        .iter()
        .filter_map(|c| match c {
            BackendCall::Midi(_, 0x90, note, velocity) => Some((*note, *velocity)),
            _ => None,
        })
        .collect()
}

impl Rig {
    fn control(&mut self) {
        self.press(JAM_CONTROL);
        self.advance(30);
    }

    fn mode(&mut self) -> Option<Modes> {
        self.ctx().modes.active_id()
    }

    /// The JAM in the Chords view, then CONTROL twice: the host page strips with the host's dump
    /// (the Grid layout, page 0, row 1).
    fn strips() -> Self {
        let mut rig = Rig::new(true);
        rig.cc(JAM_PAD_MODE, 127);
        rig.press(JAM_SCENE1 + 1);
        rig.cc(JAM_PAD_MODE, 0);
        rig.advance(30);
        assert!(rig.ctx().views.is_active(Views::Chords));
        rig.control();
        rig.control();
        assert_eq!(rig.mode(), Some(Modes::HostStrips));
        rig.app.update_model(&grid_report(1, 0, 1));
        rig.advance(60);
        rig.commands();
        rig.app.take_notifications();
        rig
    }

    /// A turn of the main encoder by one click (+1 / -1).
    fn encoder(&mut self, step: i8) {
        self.cc(JAM_KNOB_TURN, step as u8 & 0x7F);
        self.advance(30);
    }
}

#[test]
fn control_cycles_the_device_parameters_and_the_user_mode_without_host_pages() {
    let mut rig = Rig::new(false);
    rig.control();
    assert_eq!(rig.mode(), Some(Modes::DeviceParams));
    rig.control();
    assert_eq!(rig.mode(), Some(Modes::User));
    rig.control();
    assert_eq!(rig.mode(), Some(Modes::DeviceParams));
    assert!(rig.host_commands().is_empty());
    assert!(!jam_surface::are_strips_active(rig.ctx()));
}

#[test]
fn control_cycles_the_device_parameters_and_the_host_page_strips() {
    let mut rig = Rig::new(true);
    rig.commands();
    rig.control();
    assert_eq!(rig.mode(), Some(Modes::DeviceParams));
    assert!(shows(&rig).is_empty());
    rig.control();
    assert_eq!(rig.mode(), Some(Modes::HostStrips));
    assert!(jam_surface::are_strips_active(rig.ctx()));
    assert!(rig.app.take_notifications().contains("Host Pages"));
    assert_eq!(shows(&rig), [grid_show(true)]);
    rig.control();
    assert_eq!(rig.mode(), Some(Modes::DeviceParams));
    assert_eq!(shows(&rig), [grid_show(false)]);
    // From another mode CONTROL comes back to the last one (as Java's ModeMultiSelectCommand)
    rig.control();
    rig.press(JAM_LEVEL);
    rig.advance(30);
    assert_eq!(rig.mode(), Some(Modes::Volume));
    assert_eq!(shows(&rig), [grid_show(true), grid_show(false)]);
    rig.control();
    assert_eq!(rig.mode(), Some(Modes::HostStrips));
    assert_eq!(shows(&rig), [grid_show(true)]);
}

#[test]
fn the_host_page_strips_turn_the_active_row_and_the_grid_keeps_its_view() {
    let mut rig = Rig::strips();
    assert!(rig.ctx().views.is_active(Views::Chords));
    assert!(!jam_surface::is_active(rig.ctx()));

    // The strip LEDs: strips 2-7 the 6 cells of the active row (row 1: cells 6-11), 1 and 8 off
    let strips = jam_surface::fader_configs(rig.ctx()).unwrap();
    assert_eq!(strips.iter().map(|s| s.value).collect::<Vec<_>>(), [0, 64, 64, 64, 89, 32, 38, 0]);
    assert_eq!((strips[0].color, strips[7].color), (0, 0), "strips 1 and 8 are dark");
    assert_ne!(strips[1].color, 0);
    rig.app.update_model("hostpage/cell/9/value 0.5\n");
    rig.advance(30);
    assert_eq!(jam_surface::fader_configs(rig.ctx()).unwrap()[4].value, 64);

    // Strip moves: strip 3 is column 1 of the active row (cell 7), by the travel, with the touches
    rig.cc(JAM_FADER_TOUCH1 + 2, 127);
    rig.cc(JAM_FADER1 + 2, 60);
    rig.cc(JAM_FADER1 + 2, 50);
    rig.cc(JAM_FADER_TOUCH1 + 2, 0);
    rig.advance(30);
    assert_eq!(
        rig.host_commands(),
        [
            cmd_text(Cmd::HostPageCellTouch { cell: 7, epoch: 1, value: true }),
            cmd_text(Cmd::HostPageCellTurn { cell: 7, epoch: 1, unit: TurnUnit::Travel, resolution: Resolution::Normal, delta: -10 }),
            cmd_text(Cmd::HostPageCellTouch { cell: 7, epoch: 1, value: false }),
        ]
    );
    // Strips 2 and 7: columns 0 and 5 (cells 6 and 11); strips 1 and 8: nothing
    for strip in [1, 6, 0, 7] {
        rig.cc(JAM_FADER_TOUCH1 + strip, 127);
        rig.cc(JAM_FADER1 + strip, 30);
        rig.cc(JAM_FADER1 + strip, 33);
        rig.cc(JAM_FADER_TOUCH1 + strip, 0);
    }
    rig.advance(30);
    let turns: Vec<String> = rig.host_commands().into_iter().filter(|c| c.contains("Turn")).collect();
    assert_eq!(
        turns,
        [
            cmd_text(Cmd::HostPageCellTurn { cell: 6, epoch: 1, unit: TurnUnit::Travel, resolution: Resolution::Normal, delta: 3 }),
            cmd_text(Cmd::HostPageCellTurn { cell: 11, epoch: 1, unit: TurnUnit::Travel, resolution: Resolution::Normal, delta: 3 }),
        ]
    );
    // The host moves its selection to row 0: the strips follow
    rig.app.update_model("hostpage/set/selected 0\nhostpage/row 0\nhostpage/cell/selected 0\n");
    rig.advance(30);
    assert_eq!(jam_surface::fader_configs(rig.ctx()).unwrap()[1].value, 114, "Level 0.9");
    rig.cc(JAM_FADER_TOUCH1 + 1, 127);
    rig.cc(JAM_FADER1 + 1, 30);
    rig.cc(JAM_FADER1 + 1, 33);
    rig.advance(30);
    assert!(rig.host_commands().contains(&cmd_text(Cmd::HostPageCellTurn { cell: 0, epoch: 1, unit: TurnUnit::Travel, resolution: Resolution::Normal, delta: 3 })));

    // The grid: still the chords view, its pads play
    rig.commands();
    rig.app.on_midi_event(J_IN, &[0x90, 36, 100]);
    rig.app.on_midi_event(J_IN, &[0x90, 36, 0]);
    let calls = rig.commands();
    assert!(!notes(&calls).is_empty(), "{calls:?}");
    assert!(calls.commands().all(|c| c.id() as u16 >> 8 != 0x8C), "a pad is no cell press");
    assert!(rig.ctx().views.is_active(Views::Chords));
}

#[test]
fn the_main_encoder_steps_the_rows_of_the_host_page_strips_and_wraps_to_the_pages() {
    let mut rig = Rig::strips();
    // Row 1 of 3 on page 0: the next and the previous row (the host's control sets)
    rig.encoder(1);
    rig.encoder(-1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSet { set: 2 }), cmd_text(Cmd::HostPageSet { set: 0 })]);
    // The last row: the next page (its first row)
    rig.app.update_model("hostpage/set/selected 2\nhostpage/row 2\n");
    rig.advance(30);
    rig.encoder(1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 1 })]);
    // The first row of page 1: back to the previous page's last row
    rig.app.update_model(&grid_report(1, 1, 0));
    rig.advance(30);
    rig.encoder(-1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::Last, page: 0 })]);
    // The first row of the first page / the last row of the last page: nothing
    rig.app.update_model(&grid_report(1, 0, 0));
    rig.advance(30);
    rig.encoder(-1);
    rig.app.update_model(&grid_report(1, 1, 2));
    rig.advance(30);
    rig.encoder(1);
    assert!(rig.host_commands().is_empty());
    // Shift + the encoder: the encoder mode (the master volume, fine), no row
    rig.app.on_midi_event(J_IN, &SHIFT_DOWN);
    rig.encoder(-1);
    rig.app.on_midi_event(J_IN, &SHIFT_UP);
    rig.advance(30);
    assert!(rig.host_commands().is_empty());
    assert_eq!(rig.mode(), Some(Modes::HostStrips));
}

#[test]
fn select_and_a_strip_touch_assign_on_the_host_page_strips() {
    let mut rig = Rig::strips();
    // Strip 6 is column 4 of row 1 (cell 10): to remote slot 6; strip 1 has no cell
    rig.cc(JAM_SELECT, 127);
    rig.cc(JAM_FADER_TOUCH1 + 5, 127);
    rig.cc(JAM_FADER_TOUCH1 + 5, 0);
    rig.cc(JAM_FADER_TOUCH1, 127);
    rig.cc(JAM_FADER_TOUCH1, 0);
    rig.cc(JAM_SELECT, 0);
    rig.advance(30);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageCellAssign { cell: 10, epoch: 1, slot: 5 })]);
    assert!(rig.app.take_notifications().contains("Remote 6: Cutoff"));
    assert_eq!(rig.mode(), Some(Modes::HostStrips));
}

#[test]
fn the_page_buttons_step_the_sets_and_with_select_the_rows_on_the_host_page_strips() {
    let mut rig = Rig::strips();
    // The arrows stay with the grid's view (the chords view's octaves): no host command
    rig.press(JAM_NAV_UP);
    rig.press(JAM_NAV_DOWN);
    rig.press(JAM_NAV_LEFT);
    rig.press(JAM_NAV_RIGHT);
    rig.advance(30);
    assert!(rig.host_commands().is_empty());

    // < >: the previous / next set (a row of the Grid layout); the selection stays the host's
    rig.press(JAM_LEFT);
    rig.press(JAM_RIGHT);
    rig.advance(30);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSet { set: 0 }), cmd_text(Cmd::HostPageSet { set: 2 })]);
    // Select + < >: the row within the page
    rig.cc(JAM_SELECT, 127);
    rig.press(JAM_LEFT);
    rig.press(JAM_RIGHT);
    rig.cc(JAM_SELECT, 0);
    rig.advance(30);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageRow { row: 0 }), cmd_text(Cmd::HostPageRow { row: 2 })]);
    // At the last set of the page: > the next page; at the first set of the next page < the
    // previous page
    rig.app.update_model("hostpage/set/selected 2\nhostpage/row 2\n");
    rig.advance(30);
    rig.press(JAM_RIGHT);
    rig.advance(30);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 1 })]);
    rig.app.update_model("hostpage/page/selected 1\nhostpage/set/selected 0\nhostpage/row 0\n");
    rig.advance(30);
    rig.press(JAM_LEFT);
    rig.advance(30);
    // < from the first set: the previous page on its last set
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::Last, page: 0 })]);
    assert_eq!(rig.mode(), Some(Modes::HostStrips));
}

#[test]
fn the_page_buttons_select_the_device_parameter_pages_in_the_device_mode() {
    let mut rig = Rig::new(true);
    rig.app.update_model("device/exists 1\ndevice/name Helm\ndevice/param/count 24\ndevice/page/count 3\ndevice/page/0/name A\ndevice/page/1/name B\ndevice/page/2/name C\n");
    rig.advance(30);
    rig.control();
    assert_eq!(rig.mode(), Some(Modes::DeviceParams));
    rig.commands();
    rig.press(JAM_RIGHT);
    rig.advance(30);
    let calls = rig.commands();
    let pages: Vec<String> = calls.commands().filter(|c| matches!(c, Cmd::DeviceParameterPage { .. })).map(|c| format!("{c:?}")).collect();
    assert_eq!(pages, [cmd_text(Cmd::DeviceParameterPage { dev: drivenbymoss::backend::Processor::Device, page: 1 })]);
    assert!(calls.commands().all(|c| c.id() as u16 >> 8 != 0x8C));
}

#[test]
fn the_full_surface_from_the_host_page_strips_and_back() {
    let mut rig = Rig::strips();
    // Select + CONTROL: the full surface with the host source: the strips' Grid layout off,
    // then the full surface's Default on
    rig.select_control();
    assert!(jam_surface::is_active(rig.ctx()));
    assert!(rig.ctx().views.is_active(Views::SurfaceLink));
    assert_eq!(jam_surface::client(rig.ctx()).borrow().current_source(), jam_surface::HOST_SOURCE);
    rig.advance(60);
    assert_eq!(shows(&rig), [grid_show(false), show(true)]);
    // Select + CONTROL again: no Electra, so off: back to the strips and the chords view
    rig.select_control();
    rig.advance(60);
    assert!(!jam_surface::is_active(rig.ctx()));
    assert_eq!(rig.mode(), Some(Modes::HostStrips));
    assert!(rig.ctx().views.is_active(Views::Chords));
    assert_eq!(shows(&rig), [show(false), grid_show(true)]);
    // The full surface again, then CONTROL leaves it: the last of CONTROL's modes, the strips
    rig.select_control();
    rig.control();
    rig.advance(30);
    assert!(!jam_surface::is_active(rig.ctx()));
    assert_eq!(rig.mode(), Some(Modes::HostStrips));
    assert!(rig.ctx().views.is_active(Views::Chords));
    assert_eq!(shows(&rig), [grid_show(false), show(true), show(false), grid_show(true)]);
    // LEVEL leaves the strips: one show off
    rig.press(JAM_LEVEL);
    rig.advance(60);
    assert_eq!(shows(&rig), [grid_show(false)]);
    // The full surface on its own, then CONTROL from it: the strips
    rig.select_control();
    rig.advance(30);
    assert_eq!(shows(&rig), [show(true)]);
    rig.control();
    rig.advance(30);
    assert_eq!(rig.mode(), Some(Modes::HostStrips));
    assert_eq!(shows(&rig), [show(false), grid_show(true)]);
}

#[test]
fn a_track_change_keeps_the_host_page_strips() {
    let mut rig = Rig::strips();
    rig.app.update_model("track/count 3\ntrack/1/exists 1\ntrack/1/name Drums\ntrack/2/exists 1\ntrack/2/name Bass\n");
    rig.advance(60);
    rig.commands();
    rig.app.update_model("track/0/select 0\ntrack/2/select 1\n");
    rig.advance(60);
    assert_eq!(rig.mode(), Some(Modes::HostStrips));
    assert!(shows(&rig).is_empty());
    assert!(jam_surface::fader_configs(rig.ctx()).is_some());
}


const SHIFT_DOWN: [u8; 13] = [0xF0, 0x00, 0x21, 0x09, 0x15, 0x00, 0x4D, 0x50, 0x00, 0x01, 0x4D, 0x01, 0xF7];
const SHIFT_UP: [u8; 13] = [0xF0, 0x00, 0x21, 0x09, 0x15, 0x00, 0x4D, 0x50, 0x00, 0x01, 0x4D, 0x00, 0xF7];

#[test]
fn shift_and_control_show_the_first_remote_control_page() {
    // From another mode (Level, Play view): the host page strips on section 0 (zynthian's
    // remote control pages), which the host selects on its screen
    let mut rig = Rig::new(true);
    rig.press(JAM_LEVEL);
    rig.advance(30);
    rig.commands();
    rig.app.take_notifications();
    rig.app.on_midi_event(J_IN, &SHIFT_DOWN);
    rig.press(JAM_CONTROL);
    rig.app.on_midi_event(J_IN, &SHIFT_UP);
    rig.advance(30);
    assert_eq!(rig.mode(), Some(Modes::HostStrips));
    let commands = rig.host_commands();
    assert!(commands.contains(&grid_show(true)), "{commands:?}");
    assert!(commands.contains(&cmd_text(Cmd::HostPageSection { section: 0 })), "{commands:?}");
    assert!(rig.app.take_notifications().contains("Remote Controls"));
    // Again on the strips: section 0 again, no second show
    rig.app.on_midi_event(J_IN, &SHIFT_DOWN);
    rig.press(JAM_CONTROL);
    rig.app.on_midi_event(J_IN, &SHIFT_UP);
    rig.advance(30);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSection { section: 0 })]);
}

#[test]
fn shift_and_control_without_host_pages_open_the_device_window() {
    let mut rig = Rig::new(false);
    rig.commands();
    rig.app.on_midi_event(J_IN, &SHIFT_DOWN);
    rig.press(JAM_CONTROL);
    rig.app.on_midi_event(J_IN, &SHIFT_UP);
    rig.advance(30);
    assert_ne!(rig.mode(), Some(Modes::HostStrips));
    assert!(rig.host_commands().is_empty());
}

#[test]
fn select_and_control_act_like_select_and_song_with_host_pages() {
    let mut rig = Rig::strips();
    // From the strips: the full surface on the host, then off (back to the strips)
    rig.cc(JAM_SELECT, 127);
    rig.press(JAM_CONTROL);
    rig.cc(JAM_SELECT, 0);
    rig.advance(30);
    assert!(jam_surface::is_active(rig.ctx()));
    assert!(rig.ctx().views.is_active(Views::SurfaceLink));
    rig.cc(JAM_SELECT, 127);
    rig.press(JAM_CONTROL);
    rig.cc(JAM_SELECT, 0);
    rig.advance(30);
    assert!(!jam_surface::is_active(rig.ctx()));
    assert_eq!(rig.mode(), Some(Modes::HostStrips));
}

/// A page as zynthian's Grid mode reports it (zynthian-ui `dbm-grid`): 6 × 6 places, one set
/// per row of the page (page 0: 2 rows, page 1: 5 rows); places below the page's rows have set
/// -1. Page 0, row 0: a fader, a relative cell (a Lua widget's knob: no value, no text), a place
/// covered by a spanning cell (kind 0, disabled), a disabled fader; the other rows a fader each.
fn zyn_report(page: i32, row: i32) -> String {
    let rows = if page == 0 { 2 } else { 5 };
    let mut lines = vec![
        "hostpage/epoch 2".to_string(),
        "hostpage/exists 1".into(),
        "hostpage/title zynthian · Synth".into(),
        "hostpage/columns 6".into(),
        "hostpage/rows 6".into(),
        "hostpage/page/count 2".into(),
        "hostpage/page/0/name Chain".into(),
        "hostpage/page/1/name Lua".into(),
        format!("hostpage/page/selected {page}"),
        "hostpage/section/count 2".into(),
        "hostpage/section/0/name Chain".into(),
        "hostpage/section/1/name Lua".into(),
        format!("hostpage/set/count {rows}"),
    ];
    for s in 0..rows {
        lines.push(format!("hostpage/set/{s}/name Row {}", s + 1));
        lines.push(format!("hostpage/set/{s}/section {page}"));
    }
    for cell in 0..36 {
        let r = cell / 6;
        let (kind, name, value, text, enabled) = match (page, cell) {
            (0, 0) => (1, "Level", 0.9, "-6.0 dB", true),
            (0, 1) => (5, "Knob", 0.0, "", true),
            (0, 3) => (1, "Off", 0.5, "50 %", false),
            (_, c) if c % 6 == 0 && r < rows => (1, "Fader", 0.5, "50 %", true),
            _ => (0, "", 0.0, "", false),
        };
        lines.extend([
            format!("hostpage/cell/{cell}/kind {kind}"),
            format!("hostpage/cell/{cell}/name {name}"),
            format!("hostpage/cell/{cell}/color 255 80 0"),
            format!("hostpage/cell/{cell}/value {value}"),
            format!("hostpage/cell/{cell}/text {text}"),
            format!("hostpage/cell/{cell}/enabled {}", enabled as i32),
            format!("hostpage/cell/{cell}/set {}", if r < rows { r } else { -1 }),
        ]);
    }
    lines.push(format!("hostpage/set/selected {row}"));
    lines.push(format!("hostpage/row {row}"));
    lines.push(format!("hostpage/cell/selected {}", row * 6));
    lines.join("\n") + "\n"
}

#[test]
fn zynthian_grid_mode_pages_of_different_rows_relative_and_covered_cells() {
    let mut rig = Rig::strips();
    rig.app.update_model(&zyn_report(0, 0));
    rig.advance(60);
    rig.host_commands();
    // The LEDs: strip 2 the fader, strip 3 the relative cell (a dot in the middle, no value),
    // strip 4 the covered place and strip 5 the disabled fader dark
    let strips = jam_surface::fader_configs(rig.ctx()).unwrap();
    use drivenbymoss::controller::maschine::jam::surface::FaderConfig;
    assert_eq!((strips[1].fader_type, strips[1].value), (FaderConfig::TYPE_SINGLE, 114));
    assert_eq!((strips[2].fader_type, strips[2].value), (FaderConfig::TYPE_DOT, 64));
    assert_ne!(strips[2].color, 0);
    assert_eq!([(strips[3].color, strips[3].value), (strips[4].color, strips[4].value)], [(0, 0), (0, 0)]);
    // A swipe on the covered and the disabled place: nothing, not even a touch
    for strip in [3, 4] {
        rig.cc(JAM_FADER_TOUCH1 + strip, 127);
        rig.cc(JAM_FADER1 + strip, 30);
        rig.cc(JAM_FADER1 + strip, 40);
        rig.cc(JAM_FADER_TOUCH1 + strip, 0);
    }
    rig.advance(30);
    assert!(rig.host_commands().is_empty());
    // The relative cell: the touch on / off around the travel
    rig.cc(JAM_FADER_TOUCH1 + 2, 127);
    rig.cc(JAM_FADER1 + 2, 30);
    rig.cc(JAM_FADER1 + 2, 40);
    rig.cc(JAM_FADER_TOUCH1 + 2, 0);
    rig.advance(30);
    assert_eq!(
        rig.host_commands(),
        [
            cmd_text(Cmd::HostPageCellTouch { cell: 1, epoch: 2, value: true }),
            cmd_text(Cmd::HostPageCellTurn { cell: 1, epoch: 2, unit: TurnUnit::Travel, resolution: Resolution::Normal, delta: 10 }),
            cmd_text(Cmd::HostPageCellTouch { cell: 1, epoch: 2, value: false }),
        ]
    );

    // The rows: page 0 has 2, page 1 has 5 (the set count of the current page)
    rig.encoder(1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSet { set: 1 })]);
    rig.app.update_model(&zyn_report(0, 1));
    rig.advance(30);
    rig.encoder(1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 1 })]);
    rig.app.update_model(&zyn_report(1, 0));
    rig.advance(30);
    rig.encoder(1);
    rig.encoder(-1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSet { set: 1 }), cmd_text(Cmd::HostPagePage { end: PageEnd::Last, page: 0 })]);
    rig.app.update_model(&zyn_report(1, 3));
    rig.advance(30);
    rig.encoder(1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSet { set: 4 })]);
    rig.app.update_model(&zyn_report(1, 4));
    rig.advance(30);
    rig.encoder(1);
    assert!(rig.host_commands().is_empty(), "the last row of the last page");
    // Back on page 0 (its last row, 2 rows): the previous row is 0
    rig.app.update_model(&zyn_report(0, 1));
    rig.advance(30);
    rig.encoder(-1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSet { set: 0 })]);
}

#[test]
fn zynthian_grid_mode_pad_cells_send_both_edges_on_the_full_surface() {
    let mut rig = Rig::new(true);
    rig.select_control();
    rig.app.update_model(&zyn_report(0, 1));
    rig.advance(60);
    rig.host_commands();
    // The pad cell at row 1, column 0 (a momentary pad: press and release), on pad column 2
    rig.app.update_model("hostpage/cell/6/kind 3\n");
    rig.advance(30);
    let note = 36 + (7 - 2) * 8 + 1;
    rig.app.on_midi_event(J_IN, &[0x90, note, 127]);
    rig.advance(30);
    rig.app.on_midi_event(J_IN, &[0x90, note, 0]);
    rig.advance(30);
    assert_eq!(
        rig.host_commands(),
        [cmd_text(Cmd::HostPageCellPress { cell: 6, epoch: 2, value: true }), cmd_text(Cmd::HostPageCellPress { cell: 6, epoch: 2, value: false })]
    );
}

// ------------------------------------------------------------------------------------------
// zynthian's Mini pages (doc/HOST_PAGE_PLAN.md §3.8): a host page of 8 columns, a Mini page a
// row of 8 cells, its 4 context buttons as cells after the grid block

/// A host page of Mini rows as zynthian reports it: 8 columns, `rows` rows (one set per row),
/// pages Chain (6 columns), Mini 1 (6 rows), Mini 2 (4 rows); the cells all faders (column 7
/// at full value), the context buttons `8 · rows + row · 4 + k` toggles (k = 0 on), set = row.
fn mini_report(page: i32, rows: usize, row: usize) -> String {
    let mut lines = vec![
        "hostpage/epoch 3".to_string(),
        "hostpage/exists 1".into(),
        "hostpage/title zynthian · Mini".into(),
        "hostpage/columns 8".into(),
        format!("hostpage/rows {rows}"),
        "hostpage/page/count 3".into(),
        "hostpage/page/0/name Chain".into(),
        "hostpage/page/1/name Mini 1".into(),
        "hostpage/page/2/name Mini 2".into(),
        format!("hostpage/page/selected {page}"),
        "hostpage/section/count 2".into(),
        "hostpage/section/0/name Chain".into(),
        "hostpage/section/1/name Mini".into(),
        "hostpage/section/1/color 0 80 255".into(),
        "hostpage/section/selected 1".into(),
        format!("hostpage/set/count {rows}"),
    ];
    for r in 0..rows {
        lines.push(format!("hostpage/set/{r}/name Page {}", r + 1));
        lines.push(format!("hostpage/set/{r}/section 1"));
    }
    let cell = |lines: &mut Vec<String>, cell: usize, kind: i32, name: &str, value: f64, on: bool, set: usize| {
        lines.extend([
            format!("hostpage/cell/{cell}/kind {kind}"),
            format!("hostpage/cell/{cell}/name {name}"),
            format!("hostpage/cell/{cell}/color 0 80 255"),
            format!("hostpage/cell/{cell}/value {value}"),
            format!("hostpage/cell/{cell}/text {value}"),
            format!("hostpage/cell/{cell}/on {}", on as i32),
            format!("hostpage/cell/{cell}/enabled 1"),
            format!("hostpage/cell/{cell}/set {set}"),
        ]);
    };
    for r in 0..rows {
        for c in 0..8 {
            cell(&mut lines, r * 8 + c, 1, &format!("Pot {}", c + 1), if c == 7 { 1.0 } else { 0.5 }, false, r);
        }
        for k in 0..4 {
            cell(&mut lines, 8 * rows + r * 4 + k, 3, &format!("Btn {}", k + 1), 0.0, k == 0, r);
        }
    }
    lines.push(format!("hostpage/set/selected {row}"));
    lines.push(format!("hostpage/row {row}"));
    lines.push(format!("hostpage/cell/selected {}", row * 8));
    lines.join("\n") + "\n"
}

#[test]
fn mini_pages_on_the_full_surface() {
    let mut rig = Rig::new(true);
    let client = jam_surface::client(rig.ctx());
    rig.select_control();
    // A 6-column page: pad columns 2-7, strips 2-7, row 8 the sections
    rig.app.update_model(&grid_report(1, 0, 1));
    rig.advance(60);
    assert_eq!(rig.host_commands(), [show(true)]);
    assert_ne!(rig.pad_color(1, 2), 0);
    assert_eq!((rig.pad_color(0, 2), rig.pad_color(7, 2)), (0, 0));
    assert_ne!(rig.pad_color(0, 7), 0, "the section Chain");
    let strips = jam_surface::fader_configs(rig.ctx()).unwrap();
    assert_eq!((strips[0].color, strips[7].color), (0, 0));

    // An 8-column page (Mini 1, 6 rows, row 2 active): pad columns 1-8 in rows 2-7, strips 1-8,
    // row 1 the page list, row 8 pads 1-4 the active row's context buttons; no new show
    rig.app.update_model(&mini_report(1, 6, 2));
    rig.advance(60);
    let model = client.borrow().model().clone();
    assert_eq!((model.columns, model.rows, model.slots.len(), model.after_grid().len()), (8, 6, 72, 24));
    assert_eq!(model.after_grid()[2 * 4].name, "Btn 1");
    let blue = palette_index(rig.ctx(), Rgb::new(0, 80, 255));
    for y in 1..7 {
        assert_ne!(rig.pad_color(0, y), 0, "pad column 1, row {y}");
        assert_ne!(rig.pad_color(7, y), 0, "pad column 8, row {y}");
    }
    use drivenbymoss::controller::maschine::core::colors::COLOR_AMBER_LO;
    assert_eq!(rig.pad_color(0, 0), COLOR_AMBER_LO, "the page list");
    assert_ne!(rig.pad_color(1, 0), COLOR_AMBER_LO, "the current page");
    for x in 0..4 {
        assert_ne!(rig.pad_color(x, 7), 0, "context button {x}");
    }
    // The context buttons are toggles: Btn 1 on in the cells' colour, the others off a level lower
    assert_eq!(rig.pad_color(0, 7), blue, "the active row's context button which is on in the cells' colour");
    let blue_off = palette_index_for_role(rig.ctx(), Rgb::new(0, 80, 255), ColorRole::Inactive);
    assert_ne!(blue_off, blue);
    for x in 1..4 {
        assert_eq!(rig.pad_color(x, 7), blue_off, "context button {x} is off");
    }
    rig.app.update_model("hostpage/cell/57/on 1\n");
    rig.advance(30);
    assert_eq!(rig.pad_color(1, 7), blue, "context button 2 switched on");
    for x in 4..8 {
        assert_eq!(rig.pad_color(x, 7), 0, "pad {x} of row 8 is dark");
    }
    let strips = jam_surface::fader_configs(rig.ctx()).unwrap();
    assert_eq!(strips.iter().map(|s| s.value).collect::<Vec<_>>(), [64, 64, 64, 64, 64, 64, 64, 127]);
    assert!(strips.iter().all(|s| s.color != 0));
    assert!(shows(&rig).is_empty(), "a geometry change sends no show");

    // Pads: cell row · 8 + column (both edges); row 8: the active row's buttons 8 · 6 + 2 · 4 + k;
    // pads 5-8 of row 8 nothing; strip 1 is column 0 of the active row (cell 16), strip 8 cell 23
    rig.pad(0, 1);
    rig.pad(7, 6);
    rig.pad(1, 7);
    rig.pad(5, 7);
    for strip in [0u8, 7] {
        rig.cc(JAM_FADER_TOUCH1 + strip, 127);
        rig.cc(JAM_FADER1 + strip, 60);
        rig.cc(JAM_FADER1 + strip, 64);
        rig.cc(JAM_FADER_TOUCH1 + strip, 0);
    }
    rig.advance(30);
    let press = |cell, value| cmd_text(Cmd::HostPageCellPress { cell, epoch: 3, value });
    let touch = |cell, value| cmd_text(Cmd::HostPageCellTouch { cell, epoch: 3, value });
    let turn = |cell| cmd_text(Cmd::HostPageCellTurn { cell, epoch: 3, unit: TurnUnit::Travel, resolution: Resolution::Normal, delta: 4 });
    assert_eq!(
        rig.host_commands(),
        [press(0, true), press(0, false), press(47, true), press(47, false), press(57, true), press(57, false), touch(16, true), turn(16), touch(16, false), touch(23, true), turn(23), touch(23, false)]
    );

    // The context buttons follow the active row
    rig.app.update_model(&mini_report(1, 6, 5));
    rig.advance(30);
    rig.pad(0, 7);
    rig.advance(30);
    assert_eq!(rig.host_commands(), [press(68, true), press(68, false)]);

    // The encoder steps the Mini rows; at the last row the next host page (Mini 2, 4 rows)
    rig.encoder(-1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSet { set: 4 })]);
    rig.encoder(1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 2 })]);
    rig.app.update_model(&mini_report(2, 4, 0));
    rig.advance(30);
    // (the cells of the 6-row page beyond 48 stay until the host reports them empty)
    assert_eq!(client.borrow().model().slot(32).map(|s| s.name.as_str()), Some("Btn 1"));
    assert_ne!(rig.pad_color(0, 4), 0, "row 3");
    assert_eq!(rig.pad_color(0, 5), 0, "4 rows");
    rig.pad(3, 7);
    rig.advance(30);
    assert_eq!(rig.host_commands(), [press(35, true), press(35, false)]);
    // Select + PAGE: the sections (row 8 has the buttons)
    rig.cc(JAM_SELECT, 127);
    rig.press(JAM_LEFT);
    rig.cc(JAM_SELECT, 0);
    rig.advance(30);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSection { section: 0 })]);
    assert!(jam_surface::is_active(rig.ctx()));

    // Back to a 6-column page: the old layout, the sections in row 8
    rig.app.update_model(&grid_report(1, 0, 1));
    rig.advance(60);
    assert_eq!(client.borrow().model().columns, 6);
    assert_eq!((rig.pad_color(0, 2), rig.pad_color(7, 2)), (0, 0));
    assert_ne!(rig.pad_color(0, 7), 0, "the section Chain");
    rig.pad(0, 7);
    rig.advance(30);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSection { section: 0 })]);
    let strips = jam_surface::fader_configs(rig.ctx()).unwrap();
    assert_eq!((strips[0].color, strips[7].color), (0, 0));
    assert!(shows(&rig).is_empty());
}

#[test]
fn mini_pages_on_the_host_page_strips() {
    let mut rig = Rig::strips();
    // An 8-column page of one Mini row (the strips' show asks for 1 row): strips 1-8
    rig.app.update_model(&mini_report(1, 1, 0));
    rig.advance(60);
    let strips = jam_surface::fader_configs(rig.ctx()).unwrap();
    assert_eq!(strips.iter().map(|s| s.value).collect::<Vec<_>>(), [64, 64, 64, 64, 64, 64, 64, 127]);
    for strip in [0u8, 7] {
        rig.cc(JAM_FADER_TOUCH1 + strip, 127);
        rig.cc(JAM_FADER1 + strip, 60);
        rig.cc(JAM_FADER1 + strip, 64);
        rig.cc(JAM_FADER_TOUCH1 + strip, 0);
    }
    rig.advance(30);
    let commands = rig.host_commands();
    let cells: Vec<_> = commands.iter().filter(|c| c.contains("CellTurn")).collect();
    assert_eq!(cells, [&cmd_text(Cmd::HostPageCellTurn { cell: 0, epoch: 3, unit: TurnUnit::Travel, resolution: Resolution::Normal, delta: 4 }), &cmd_text(Cmd::HostPageCellTurn { cell: 7, epoch: 3, unit: TurnUnit::Travel, resolution: Resolution::Normal, delta: 4 })]);
    // The grid keeps its view; the context buttons are bound nowhere
    assert!(rig.ctx().views.is_active(Views::Chords));
    // The encoder: one row a page, so the next page
    rig.encoder(1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 2 })]);
    // Back to 6 columns: strips 2-7
    rig.app.update_model(&grid_report(1, 0, 1));
    rig.advance(60);
    let strips = jam_surface::fader_configs(rig.ctx()).unwrap();
    assert_eq!((strips[0].color, strips[7].color), (0, 0));
    assert!(shows(&rig).is_empty());
}

/// The host's toggles and triggers on the full surface: off a level lower than on, also in the
/// rows which are not active; the continuous cells as before.
#[test]
fn switches_on_the_full_surface_are_drawn_by_their_on_state() {
    let mut rig = Rig::new(true);
    rig.select_control();
    // Row 0 (Mixer, grey: the whites) active: Level (selected), Balance, Mute (a toggle, no on
    // reported), Panic (a trigger); cell c of row 0 is pad (c + 1, 1)
    rig.app.update_model(&grid_report(1, 0, 0));
    rig.advance(60);
    let grey = Rgb::new(200, 200, 200);
    let level = |rig: &mut Rig, role| palette_index_for_role(rig.ctx(), grey, role);
    let (full, medium, dim) = (level(&mut rig, ColorRole::Normal), level(&mut rig, ColorRole::Inactive), level(&mut rig, ColorRole::Disabled));
    assert!(full != medium && medium != dim && full != dim);
    assert_eq!(rig.pad_color(2, 1), full, "a continuous cell unchanged");
    assert_eq!((rig.pad_color(3, 1), rig.pad_color(4, 1)), (medium, medium), "the toggle and the trigger off");
    // The toggle on, the trigger held
    rig.app.update_model("hostpage/cell/2/on 1\nhostpage/cell/3/on 1\n");
    rig.advance(30);
    assert_eq!((rig.pad_color(3, 1), rig.pad_color(4, 1)), (full, full), "the toggle on, the trigger held");
    assert_eq!(rig.pad_color(2, 1), full);
    // Row 1 active: row 0 a level lower, an off switch there one more (the dim level)
    rig.app.update_model("hostpage/cell/3/on 0\nhostpage/set/selected 1\nhostpage/row 1\nhostpage/cell/selected 6\n");
    rig.advance(30);
    assert_eq!((rig.pad_color(2, 1), rig.pad_color(3, 1), rig.pad_color(4, 1)), (medium, medium, dim), "an inactive row: continuous, on, off");
    // A disabled toggle keeps the disabled look
    rig.app.update_model("hostpage/cell/2/enabled 0\nhostpage/cell/2/on 1\n");
    rig.advance(30);
    assert_eq!(rig.pad_color(3, 1), dim);
}

/// The host page strips over a toggle or a trigger: the whole strip, on full, off a level lower;
/// a continuous cell its value.
#[test]
fn the_strips_show_switches_on_or_off() {
    let mut rig = Rig::strips();
    rig.app.update_model("hostpage/set/selected 0\nhostpage/row 0\nhostpage/cell/selected 0\n");
    rig.advance(60);
    let grey = Rgb::new(200, 200, 200);
    let full = palette_index_for_role(rig.ctx(), grey, ColorRole::Normal);
    let medium = palette_index_for_role(rig.ctx(), grey, ColorRole::Inactive);
    // Strips 2-7: cells 0-5 (Level, Balance, Mute, Panic, nothing, nothing)
    let strips = jam_surface::fader_configs(rig.ctx()).unwrap();
    let configs = |strips: &[drivenbymoss::controller::maschine::jam::surface::FaderConfig]| strips[1..5].iter().map(|s| (s.value, s.color)).collect::<Vec<_>>();
    assert_eq!(configs(&strips), [(114, full), (64, full), (127, medium), (127, medium)]);
    rig.app.update_model("hostpage/cell/2/on 1\nhostpage/cell/3/on 1\n");
    rig.advance(30);
    let strips = jam_surface::fader_configs(rig.ctx()).unwrap();
    assert_eq!(configs(&strips), [(114, full), (64, full), (127, full), (127, full)]);
}

/// A host page of zynthian's controller screens as the Grid layout reports it
/// (doc/HOST_PAGE_PLAN.md §3.9): 4 columns, 4 rows (a screen a row, controller k in column k;
/// screen 1 has 2 controllers, its places 6 and 7 empty), the control sets the paging window of
/// `set_rows` rows (2 while 8 controllers are paged, else 1: `HostCellSet` = row / set_rows, the
/// empty places too); pages Chain, Helm 1-4, Helm 5-8. Cell c: a fader at the value c / 16.
fn screens_report(page: i32, set_rows: usize, row: usize) -> String {
    let sets = 4 / set_rows;
    let mut lines = vec![
        "hostpage/epoch 4".to_string(),
        "hostpage/exists 1".into(),
        "hostpage/title zynthian · Synth".into(),
        "hostpage/columns 4".into(),
        "hostpage/rows 4".into(),
        "hostpage/page/count 3".into(),
        "hostpage/page/0/name Chain".into(),
        "hostpage/page/1/name Helm 1-4".into(),
        "hostpage/page/2/name Helm 5-8".into(),
        format!("hostpage/page/selected {page}"),
        "hostpage/section/count 2".into(),
        "hostpage/section/0/name Chain".into(),
        "hostpage/section/0/color 200 200 200".into(),
        "hostpage/section/1/name Helm".into(),
        "hostpage/section/1/color 255 80 0".into(),
        "hostpage/section/selected 1".into(),
        format!("hostpage/set/count {sets}"),
    ];
    for s in 0..sets {
        lines.push(format!("hostpage/set/{s}/name Window {}", s + 1));
        lines.push(format!("hostpage/set/{s}/section 1"));
    }
    for cell in 0..16 {
        let set = cell / 4 / set_rows;
        if cell == 6 || cell == 7 {
            lines.extend([format!("hostpage/cell/{cell}/kind 0"), format!("hostpage/cell/{cell}/enabled 0"), format!("hostpage/cell/{cell}/set {set}")]);
            continue;
        }
        lines.extend([
            format!("hostpage/cell/{cell}/kind 1"),
            format!("hostpage/cell/{cell}/name C{cell}"),
            format!("hostpage/cell/{cell}/color 255 80 0"),
            format!("hostpage/cell/{cell}/value {}", cell as f64 / 16.0),
            format!("hostpage/cell/{cell}/text T{cell}"),
            format!("hostpage/cell/{cell}/enabled 1"),
            format!("hostpage/cell/{cell}/set {set}"),
        ]);
    }
    lines.push(format!("hostpage/set/selected {}", row / set_rows));
    lines.push(format!("hostpage/row {row}"));
    lines.push(format!("hostpage/cell/selected {}", row * 4));
    lines.join("\n") + "\n"
}

/// The strips' values (0 for a dark one) and whether each is lit.
fn strip_values(rig: &mut Rig) -> Vec<(i32, bool)> {
    jam_surface::fader_configs(rig.ctx()).unwrap().iter().map(|s| (s.value, s.color != 0)).collect()
}

/// The value of cell c on a strip (c / 16 of 127), lit.
fn strip(cell: usize) -> (i32, bool) {
    ((cell as f64 / 16.0 * 127.0).round() as i32, true)
}

#[test]
fn screen_pages_on_the_full_surface() {
    let mut rig = Rig::new(true);
    let client = jam_surface::client(rig.ctx());
    rig.select_control();
    assert_eq!(rig.host_commands(), [show(true)]);
    // Paging 8: sets of two rows, rows 2 and 3 (set 1) active
    rig.app.update_model(&screens_report(1, 2, 2));
    rig.advance(60);
    assert!(jam_surface::shows_host_screen_page(rig.ctx()));
    assert_eq!(client.borrow().model().columns, 4);
    let orange = Rgb::new(255, 80, 0);
    let full = palette_index_for_role(rig.ctx(), orange, ColorRole::Normal);
    let medium = palette_index_for_role(rig.ctx(), orange, ColorRole::Inactive);
    // Pad columns 1-4 of rows 2-5: the active set's rows (pad rows 4, 5) full, the others a level
    // lower; the empty places 6, 7 and pad columns 5-8 dark; row 1 the pages, row 8 the sections
    for y in 1..5usize {
        for x in 0..4usize {
            let cell = (y - 1) * 4 + x;
            let expected = if cell == 6 || cell == 7 {
                0
            } else if y >= 3 {
                full
            } else {
                medium
            };
            // (the selected cell 8 blinks in its pale colour)
            if cell != 8 {
                assert_eq!(rig.pad_color(x as i32, y as i32), expected, "pad ({x}, {y})");
            }
        }
        for x in 4..8 {
            assert_eq!(rig.pad_color(x, y as i32), 0, "pad column {} dark", x + 1);
        }
    }
    assert_eq!((rig.pad_color(0, 5), rig.pad_color(0, 6)), (0, 0), "rows 6-7 dark");
    assert_ne!(rig.pad_color(1, 7), 0, "the section Helm");
    // Strips 1-4 the set's upper row (cells 8-11), 5-8 its lower row (12-15)
    assert_eq!(strip_values(&mut rig), (8..16).map(strip).collect::<Vec<_>>());
    // Pads: cell row · 4 + column; strips 1 and 8: cells 8 and 15
    rig.pad(0, 1);
    rig.pad(3, 4);
    rig.pad(5, 2);
    for s in [0u8, 7] {
        rig.cc(JAM_FADER_TOUCH1 + s, 127);
        rig.cc(JAM_FADER1 + s, 60);
        rig.cc(JAM_FADER1 + s, 64);
        rig.cc(JAM_FADER_TOUCH1 + s, 0);
    }
    rig.advance(30);
    let press = |cell, value| cmd_text(Cmd::HostPageCellPress { cell, epoch: 4, value });
    let touch = |cell, value| cmd_text(Cmd::HostPageCellTouch { cell, epoch: 4, value });
    let turn = |cell| cmd_text(Cmd::HostPageCellTurn { cell, epoch: 4, unit: TurnUnit::Travel, resolution: Resolution::Normal, delta: 4 });
    assert_eq!(rig.host_commands(), [press(0, true), press(0, false), press(15, true), press(15, false), touch(8, true), turn(8), touch(8, false), touch(15, true), turn(15), touch(15, false)]);
    // The encoder steps the sets (the window), at the last the next page; no new show
    rig.encoder(-1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSet { set: 0 })]);
    rig.encoder(1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 2 })]);
    // The first set: strips 1-4 cells 0-3, 5-8 cells 4, 5 and the two empty places (dark)
    rig.app.update_model(&screens_report(1, 2, 1));
    rig.advance(30);
    let mut expected: Vec<_> = (0..6).map(strip).collect();
    expected.extend([(0, false), (0, false)]);
    assert_eq!(strip_values(&mut rig), expected);
    rig.encoder(-1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::Last, page: 0 })]);

    // Paging 4: a set a row; row 1 active (its 2 controllers on strips 1-2, 3-8 dark)
    rig.app.update_model(&screens_report(1, 1, 1));
    rig.advance(30);
    let mut expected = vec![strip(4), strip(5)];
    expected.extend([(0, false); 6]);
    assert_eq!(strip_values(&mut rig), expected);
    // Row 0 a level lower, row 2 too; row 1 full
    assert_eq!((rig.pad_color(1, 1), rig.pad_color(1, 2), rig.pad_color(1, 3)), (medium, full, medium));
    rig.encoder(1);
    rig.encoder(1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSet { set: 2 }), cmd_text(Cmd::HostPageSet { set: 2 })]);
    // UP / DOWN: the rows
    rig.press(JAM_NAV_DOWN);
    rig.advance(30);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageRow { row: 2 })]);
    assert!(shows(&rig).is_empty(), "a geometry change sends no show");

    // A 6-column page: the old layout (pad columns 2-7, strips 2-7)
    rig.app.update_model(&grid_report(1, 0, 1));
    rig.advance(60);
    assert!(!jam_surface::shows_host_screen_page(rig.ctx()));
    assert_eq!((rig.pad_color(0, 2), rig.pad_color(7, 2)), (0, 0));
    assert_ne!(rig.pad_color(1, 2), 0);
    let strips = jam_surface::fader_configs(rig.ctx()).unwrap();
    assert_eq!((strips[0].color, strips[7].color), (0, 0));
}

#[test]
fn screen_pages_on_the_host_page_strips() {
    let mut rig = Rig::strips();
    // Paging 8: strips 1-4 the upper row of the active set, 5-8 its lower row
    rig.app.update_model(&screens_report(1, 2, 3));
    rig.advance(60);
    assert!(jam_surface::strips_show_screen_page(rig.ctx()));
    assert_eq!(strip_values(&mut rig), (8..16).map(strip).collect::<Vec<_>>());
    rig.cc(JAM_FADER_TOUCH1 + 4, 127);
    rig.cc(JAM_FADER1 + 4, 60);
    rig.cc(JAM_FADER1 + 4, 64);
    rig.advance(30);
    let commands = rig.host_commands();
    assert!(commands.contains(&cmd_text(Cmd::HostPageCellTurn { cell: 12, epoch: 4, unit: TurnUnit::Travel, resolution: Resolution::Normal, delta: 4 })), "{commands:?}");
    rig.cc(JAM_FADER_TOUCH1 + 4, 0);
    // Select + a strip touch: its cell to the remote slot
    rig.cc(JAM_SELECT, 127);
    rig.cc(JAM_FADER_TOUCH1 + 5, 127);
    rig.cc(JAM_FADER_TOUCH1 + 5, 0);
    rig.cc(JAM_SELECT, 0);
    rig.advance(30);
    assert!(rig.host_commands().contains(&cmd_text(Cmd::HostPageCellAssign { cell: 13, epoch: 4, slot: 5 })));
    // The encoder: the sets, at the last the next page
    rig.encoder(1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 2 })]);
    rig.encoder(-1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSet { set: 0 })]);
    // Paging 4: strips 1-4 the row, 5-8 dark
    rig.app.update_model(&screens_report(1, 1, 3));
    rig.advance(30);
    let mut expected: Vec<_> = (12..16).map(strip).collect();
    expected.extend([(0, false); 4]);
    assert_eq!(strip_values(&mut rig), expected);
    assert!(rig.ctx().views.is_active(Views::Chords), "the grid keeps its view");
    // Back to 6 columns: strips 2-7
    rig.app.update_model(&grid_report(1, 0, 1));
    rig.advance(60);
    let strips = jam_surface::fader_configs(rig.ctx()).unwrap();
    assert_eq!((strips[0].color, strips[7].color), (0, 0));
    assert!(shows(&rig).is_empty());
}

/// While the browser is open (BROWSE), the main encoder selects in it: neither the host page
/// strips nor the full surface step the rows.
#[test]
fn the_browser_takes_the_main_encoder() {
    // The host page strips: a plain turn steps the rows, not while browsing
    let mut rig = Rig::strips();
    rig.encoder(1);
    assert!(rig.host_commands().iter().any(|c| c.contains("HostPage")));
    rig.app.update_model("browser/exists 1\n");
    rig.advance(30);
    rig.commands();
    rig.encoder(1);
    assert!(!rig.host_commands().iter().any(|c| c.contains("HostPage")), "the strips took the encoder while browsing");
    rig.app.update_model("browser/exists 0\n");
    rig.advance(30);
    rig.commands();
    rig.encoder(1);
    assert!(rig.host_commands().iter().any(|c| c.contains("HostPage")));

    // The full surface on the host's pages: the same
    rig.select_control();
    rig.commands();
    rig.app.update_model("browser/exists 1\n");
    rig.advance(30);
    rig.commands();
    rig.encoder(1);
    assert!(!rig.host_commands().iter().any(|c| c.contains("HostPage")), "the full surface took the encoder while browsing");
}
