// Copyright (c) 2026 Hannes Janetzek
// Licensed under LGPLv3 - http://www.gnu.org/licenses/lgpl-3.0.txt

//! The host's pages in its Grid layout on the Maschine Mk2's parameters mode
//! (doc/HOST_PAGE_PLAN.md §5.2): with the host's pages the Parameters mode drives them; encoders
//! 2-7 turn the 6 cells of the host's active row, 1 and 8 nothing; the main encoder and ◂ ▸ step
//! the rows (and the pages at their ends), Shift + ◂ ▸ the pages; the displays show the cells'
//! names and values, the page and the row. Without the host's pages the mode is as before.

use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use drivenbymoss::app::App;
use drivenbymoss::backend::{BackendCall, RecordedCalls, RecordingBackend};
use drivenbymoss::controller::maschine::mk::surface as mk;
use drivenbymoss::framework::ctx::Ctx;
use drivenbymoss::framework::ids::Modes;
use drivenbymoss::protocol::{Cmd, HostPageLayout, PageEnd, Resolution, TurnUnit};

const IN: i32 = 3;
const OUT: i32 = 5;

/// The headers of the two lines of the MCU display.
const DISPLAY_LINE_1: [u8; 7] = [0xF0, 0x00, 0x00, 0x66, 0x14, 0x12, 0x00];
const DISPLAY_LINE_2: [u8; 7] = [0xF0, 0x00, 0x00, 0x66, 0x14, 0x12, 0x38];

struct Rig {
    app: App,
    backend: Rc<RecordingBackend>,
    time: u64,
}

impl Rig {
    /// The Mk2 on a binary host which handles all commands (with them the host's pages) or none.
    fn new(host_pages: bool) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let count = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("dbm-test-mk2-host-grid-{}-{count}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("DrivenByMoss4Reaper.config"), "CONTROLLER_INSTANCE0=de.mossgrabers.reaper.controller.ni.maschine.mk3.MaschineMk2ControllerInstance\n").unwrap();
        let backend = Rc::new(RecordingBackend { inputs: vec![(IN, "Maschine MK2 In".into())], outputs: vec![(OUT, "Maschine MK2 Out".into())], ..Default::default() });
        if host_pages {
            *backend.handled.borrow_mut() = Some(Vec::new());
        }
        let mut app = App::new(backend.clone(), dir.to_str().unwrap(), 7, 22);
        app.start_infrastructure();
        app.update_model("track/count 1\ntrack/0/exists 1\ntrack/0/name Synth\ntrack/0/select 1\n");
        let mut rig = Rig { app, backend, time: 0 };
        rig.advance(1100);
        rig.backend.take_calls();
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

    fn mode(&mut self) -> Option<Modes> {
        self.ctx().modes.active_id()
    }

    fn cc(&mut self, control: i32, value: u8) {
        self.app.on_midi_event(IN, &[0xB0, control as u8, value]);
    }

    fn press(&mut self, control: i32) {
        self.cc(control, 127);
        self.cc(control, 0);
        self.advance(30);
    }

    /// The Parameters button above the display.
    fn parameters(&mut self) {
        self.press(mk::MODE_BUTTON_8);
    }

    /// Turn knob `index` (0..7) by `delta` clicks (two's complement).
    fn knob(&mut self, index: i32, delta: i8) {
        self.cc(mk::MODE_KNOB_1 + index, delta as u8 & 0x7F);
    }

    fn encoder(&mut self, delta: i8) {
        self.cc(mk::ENCODER, delta as u8 & 0x7F);
        self.advance(30);
    }

    /// The host page commands since the last call.
    fn host_commands(&self) -> Vec<String> {
        self.backend.take_calls().commands().filter(|c| c.id() as u16 >> 8 == 0x8C).map(|c| format!("{c:?}")).collect()
    }

    /// The parameters mode on the host's pages with the host's dump (page 0, row 1).
    fn host_grid() -> Self {
        let mut rig = Rig::new(true);
        rig.parameters();
        assert_eq!(rig.mode(), Some(Modes::DeviceParams));
        rig.app.update_model(&grid_report(1, 0, 1));
        rig.advance(60);
        rig.backend.take_calls();
        rig
    }

    /// The last two display lines after the next flush.
    fn display(&mut self) -> (String, String) {
        self.ctx().text_display.as_mut().unwrap().force_flush();
        self.advance(30);
        let calls = self.backend.take_calls();
        let line = |header: [u8; 7]| {
            calls
                .iter()
                .rev()
                .find_map(|c| match c {
                    BackendCall::SendMidi(OUT, d) if d.len() > 8 && d[..7] == header => Some(String::from_utf8_lossy(&d[7..d.len() - 1]).to_string()),
                    _ => None,
                })
                .unwrap_or_default()
        };
        (line(DISPLAY_LINE_1), line(DISPLAY_LINE_2))
    }
}

fn cmd_text(cmd: Cmd) -> String {
    format!("{cmd:?}")
}

fn grid_show(on: bool) -> String {
    cmd_text(Cmd::HostPageShow { columns: 6, rows: 1, encoders: 6, rows_per_set: 1, layout: HostPageLayout::Grid, value: on })
}

fn turn(cell: usize, delta: i32, resolution: Resolution) -> String {
    cmd_text(Cmd::HostPageCellTurn { cell, epoch: 1, unit: TurnUnit::Detent, resolution, delta })
}

/// A page in zynthian's Grid layout: rows of 6 cells, one control set per row; 2 pages, this one
/// with 3 rows (Mixer: 4 cells; Helm 1: 6; Helm 2: 1).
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
        "hostpage/section/1/name Helm".into(),
        "hostpage/set/count 3".into(),
    ];
    for (s, (name, section)) in [("Mixer", 0), ("Helm 1", 1), ("Helm 2", 1)].iter().enumerate() {
        lines.push(format!("hostpage/set/{s}/name {name}"));
        lines.push(format!("hostpage/set/{s}/section {section}"));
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
        lines.extend([
            format!("hostpage/cell/{cell}/kind {kind}"),
            format!("hostpage/cell/{cell}/name {name}"),
            format!("hostpage/cell/{cell}/value {value}"),
            format!("hostpage/cell/{cell}/text {text}"),
            format!("hostpage/cell/{cell}/enabled 1"),
            format!("hostpage/cell/{cell}/set {}", cell / 6),
        ]);
    }
    lines.push(format!("hostpage/set/selected {row}"));
    lines.push(format!("hostpage/row {row}"));
    lines.push(format!("hostpage/cell/selected {}", row * 6 + 1));
    lines.join("\n") + "\n"
}

#[test]
fn without_host_pages_the_parameters_mode_is_unchanged() {
    let mut rig = Rig::new(false);
    rig.app.update_model("device/exists 1\ndevice/name Helm\ndevice/param/count 8\ndevice/param/0/exists 1\ndevice/param/0/name Cutoff\n");
    rig.advance(30);
    rig.parameters();
    assert_eq!(rig.mode(), Some(Modes::DeviceParams));
    rig.knob(0, 1);
    rig.encoder(1);
    rig.advance(1500);
    let (top, _) = rig.display();
    assert!(top.starts_with(">Cutof"), "{top}");
    let calls = rig.backend.take_calls();
    assert!(calls.commands().all(|c| c.id() as u16 >> 8 != 0x8C));
}

#[test]
fn the_parameters_mode_shows_the_host_grid_with_host_pages() {
    let mut rig = Rig::new(true);
    assert!(rig.host_commands().is_empty());
    rig.parameters();
    assert_eq!(rig.mode(), Some(Modes::DeviceParams));
    assert_eq!(rig.host_commands(), [grid_show(true)]);
    // Another mode: off; Parameters again: on
    rig.press(mk::MODE_BUTTON_1);
    assert_eq!(rig.mode(), Some(Modes::Volume));
    assert_eq!(rig.host_commands(), [grid_show(false)]);
    rig.parameters();
    assert_eq!(rig.host_commands(), [grid_show(true)]);
    // CONTROL still adds a track
    rig.press(mk::CHANNEL);
    let calls = rig.backend.take_calls();
    assert!(calls.commands().any(|c| matches!(c, Cmd::TrackAdd { .. })), "{calls:?}");
    assert_eq!(rig.mode(), Some(Modes::DeviceParams));
}

#[test]
fn encoders_2_to_7_turn_the_cells_of_the_active_row() {
    let mut rig = Rig::host_grid();
    // Row 1: cells 6-11; encoder 2 is column 0, encoder 7 column 5; 1 and 8 nothing
    for knob in 0..8 {
        rig.knob(knob, 1);
    }
    rig.knob(3, -2);
    rig.advance(30);
    assert_eq!(
        rig.host_commands(),
        [
            turn(6, 1, Resolution::Normal),
            turn(7, 1, Resolution::Normal),
            turn(8, 1, Resolution::Normal),
            turn(9, 1, Resolution::Normal),
            turn(10, 1, Resolution::Normal),
            turn(11, 1, Resolution::Normal),
            turn(8, -2, Resolution::Normal),
        ]
    );
    // The touches of encoders 2 and 8
    rig.cc(mk::MODE_KNOB_TOUCH_1 + 1, 127);
    rig.cc(mk::MODE_KNOB_TOUCH_1 + 1, 0);
    rig.cc(mk::MODE_KNOB_TOUCH_1 + 7, 127);
    rig.cc(mk::MODE_KNOB_TOUCH_1 + 7, 0);
    rig.advance(30);
    assert_eq!(
        rig.host_commands(),
        [cmd_text(Cmd::HostPageCellTouch { cell: 6, epoch: 1, value: true }), cmd_text(Cmd::HostPageCellTouch { cell: 6, epoch: 1, value: false })]
    );
    // With Shift (the transport's ◂ without dbm-nihost): fine
    rig.cc(mk::STOP, 127);
    rig.knob(2, 1);
    rig.cc(mk::STOP, 0);
    rig.advance(30);
    assert_eq!(rig.host_commands(), [turn(7, 1, Resolution::Fine)]);
    // Row 0 has 4 cells: encoders 6 and 7 have none
    rig.app.update_model("hostpage/set/selected 0\nhostpage/row 0\n");
    rig.advance(30);
    rig.knob(1, 1);
    rig.knob(5, 1);
    rig.knob(6, 1);
    rig.advance(30);
    assert_eq!(rig.host_commands(), [turn(0, 1, Resolution::Normal)]);
}

#[test]
fn the_main_encoder_steps_the_rows_and_wraps_to_the_pages() {
    let mut rig = Rig::host_grid();
    rig.encoder(1);
    rig.encoder(-1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSet { set: 2 }), cmd_text(Cmd::HostPageSet { set: 0 })]);
    // The last row of page 0: the next page
    rig.app.update_model(&grid_report(1, 0, 2));
    rig.advance(30);
    rig.encoder(1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 1 })]);
    // The first row of page 1: the previous page's last row
    rig.app.update_model(&grid_report(1, 1, 0));
    rig.advance(30);
    rig.encoder(-1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::Last, page: 0 })]);
    // The ends of the first and the last page: nothing
    rig.app.update_model(&grid_report(1, 0, 0));
    rig.advance(30);
    rig.encoder(-1);
    rig.app.update_model(&grid_report(1, 1, 2));
    rig.advance(30);
    rig.encoder(1);
    assert!(rig.host_commands().is_empty());
    assert_eq!(rig.mode(), Some(Modes::DeviceParams));
    // ◂ ▸: the rows as the encoder; Shift (the transport's ◂ without dbm-nihost) + ◂ ▸: the pages
    rig.app.update_model(&grid_report(1, 0, 1));
    rig.advance(30);
    rig.press(mk::CURSOR_RIGHT);
    rig.press(mk::CURSOR_LEFT);
    rig.cc(mk::STOP, 127);
    rig.press(mk::CURSOR_RIGHT);
    rig.cc(mk::STOP, 0);
    rig.advance(30);
    assert_eq!(
        rig.host_commands(),
        [cmd_text(Cmd::HostPageSet { set: 2 }), cmd_text(Cmd::HostPageSet { set: 0 }), cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 1 })]
    );
}

#[test]
fn the_displays_show_the_cells_the_page_and_the_row() {
    let mut rig = Rig::host_grid();
    // After the notification of the mode
    rig.advance(1500);
    let (top, bottom) = rig.display();
    let cells = |line: &str| line.chars().collect::<Vec<_>>().chunks(7).map(|c| c.iter().collect::<String>().trim_end().to_string()).collect::<Vec<_>>();
    // Row 1 (Helm 1): cells 6-11, the host's selected cell 7 marked; 1 and 8: page and row
    assert_eq!(cells(&top), ["Chain", "Wave", ">Trnsp", "Tune", "Volume", "Cutoff", "Rsonnc", "P1/2"], "{top}");
    assert_eq!(cells(&bottom), ["Helm 1", "Saw", "0 st", "+0 ct", "70 %", "2.00kH", "30 %", "R2/3"], "{bottom}");
    // Row 0 has 4 cells: the columns of encoders 6 and 7 are empty
    rig.app.update_model("hostpage/set/selected 0\nhostpage/row 0\nhostpage/cell/selected 1\nhostpage/cell/0/text -7.0 dB\n");
    rig.advance(30);
    let (top, bottom) = rig.display();
    assert_eq!(cells(&top), ["Chain", "Level", ">Balan", "Mute", "Panic", "", "", "P1/2"], "{top}");
    assert_eq!(cells(&bottom), ["Mixer", "-7.0dB", "C", "Off", "Fire", "", "", "R1/3"], "{bottom}");
}

#[test]
fn a_switch_without_a_value_text_shows_on_or_off() {
    let mut rig = Rig::host_grid();
    rig.advance(1500);
    let cells = |line: &str| line.chars().collect::<Vec<_>>().chunks(7).map(|c| c.iter().collect::<String>().trim_end().to_string()).collect::<Vec<_>>();
    // Row 0 without value texts: the toggle (no on reported: off) and the trigger "Off", the
    // continuous cell blank
    rig.app.update_model("hostpage/set/selected 0\nhostpage/row 0\nhostpage/cell/1/text \nhostpage/cell/2/text \nhostpage/cell/3/text \n");
    rig.advance(30);
    let (_, bottom) = rig.display();
    assert_eq!(cells(&bottom), ["Mixer", "-6.0dB", "", "Off", "Off", "", "", "R1/3"], "{bottom}");
    // On: the toggle by its value, the trigger while held
    rig.app.update_model("hostpage/cell/2/on 1\nhostpage/cell/3/on 1\n");
    rig.advance(30);
    let (_, bottom) = rig.display();
    assert_eq!(cells(&bottom), ["Mixer", "-6.0dB", "", "On", "On", "", "", "R1/3"], "{bottom}");
    // The host's text wins
    rig.app.update_model("hostpage/cell/2/text Muted\n");
    rig.advance(30);
    let (_, bottom) = rig.display();
    assert_eq!(cells(&bottom), ["Mixer", "-6.0dB", "", "Muted", "On", "", "", "R1/3"], "{bottom}");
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
    let mut rig = Rig::host_grid();
    rig.app.update_model(&zyn_report(0, 0));
    rig.advance(1500);
    rig.host_commands();
    // The display: the relative cell with its name and no value, the covered and the disabled
    // places blank
    let (top, bottom) = rig.display();
    let cells = |line: &str| line.chars().collect::<Vec<_>>().chunks(7).map(|c| c.iter().collect::<String>().trim_end().to_string()).collect::<Vec<_>>();
    assert_eq!(&cells(&top)[1..5], [">Level", "Knob", "", ""], "{top}");
    assert_eq!(&cells(&bottom)[1..5], ["-6.0dB", "", "", ""], "{bottom}");
    // Encoders 4 and 5 (the covered and the disabled place): nothing, also no touch
    for knob in [3, 4] {
        rig.cc(mk::MODE_KNOB_TOUCH_1 + knob, 127);
        rig.knob(knob, 1);
        rig.cc(mk::MODE_KNOB_TOUCH_1 + knob, 0);
    }
    rig.advance(30);
    assert!(rig.host_commands().is_empty());
    // The relative cell: touch on, detents, touch off
    rig.cc(mk::MODE_KNOB_TOUCH_1 + 2, 127);
    rig.knob(2, -3);
    rig.cc(mk::MODE_KNOB_TOUCH_1 + 2, 0);
    rig.advance(30);
    assert_eq!(
        rig.host_commands(),
        [
            cmd_text(Cmd::HostPageCellTouch { cell: 1, epoch: 2, value: true }),
            cmd_text(Cmd::HostPageCellTurn { cell: 1, epoch: 2, unit: TurnUnit::Detent, resolution: Resolution::Normal, delta: -3 }),
            cmd_text(Cmd::HostPageCellTouch { cell: 1, epoch: 2, value: false }),
        ]
    );
    // The rows: page 0 has 2, page 1 has 5
    rig.app.update_model(&zyn_report(0, 1));
    rig.advance(30);
    rig.encoder(1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 1 })]);
    rig.app.update_model(&zyn_report(1, 0));
    rig.advance(30);
    rig.encoder(-1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::Last, page: 0 })]);
    rig.app.update_model(&zyn_report(1, 3));
    rig.advance(30);
    rig.encoder(1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSet { set: 4 })]);
}

#[test]
fn the_arrows_next_to_the_displays_switch_the_host_pages() {
    let mut rig = Rig::host_grid();
    // Page 0, row 1: > the next page, on its first row; < from page 1: the previous page, first row
    rig.press(mk::PAGE_RIGHT);
    rig.press(mk::PAGE_LEFT);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 1 })]);
    rig.app.update_model(&grid_report(1, 1, 2));
    rig.advance(30);
    rig.press(mk::PAGE_LEFT);
    rig.press(mk::PAGE_RIGHT);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 0 })]);
}

#[test]
fn without_host_pages_the_arrows_next_to_the_displays_send_no_host_page() {
    let mut rig = Rig::new(false);
    rig.app.update_model("device/exists 1\ndevice/name Helm\n");
    rig.parameters();
    rig.backend.take_calls();
    rig.press(mk::PAGE_RIGHT);
    let calls = rig.backend.take_calls();
    assert!(calls.commands().all(|c| c.id() as u16 >> 8 != 0x8C));
}

/// A host page of zynthian's Mini rows (doc/HOST_PAGE_PLAN.md §3.8) as the Mk2's show (one row)
/// gets it: 8 columns, one row (the Mini page `page`), its 4 context buttons as the cells 8-11.
fn mini_report(page: i32) -> String {
    let mut lines = vec![
        "hostpage/epoch 1".to_string(),
        "hostpage/exists 1".into(),
        "hostpage/columns 8".into(),
        "hostpage/rows 1".into(),
        "hostpage/page/count 3".into(),
        "hostpage/page/0/name Chain".into(),
        "hostpage/page/1/name Mini 1".into(),
        "hostpage/page/2/name Mini 2".into(),
        format!("hostpage/page/selected {page}"),
        "hostpage/set/count 1".into(),
        format!("hostpage/set/0/name Bank {page}"),
    ];
    for cell in 0..12 {
        let (kind, name) = if cell < 8 { (1, format!("Pot {}", cell + 1)) } else { (3, format!("Btn {}", cell - 7)) };
        lines.extend([
            format!("hostpage/cell/{cell}/kind {kind}"),
            format!("hostpage/cell/{cell}/name {name}"),
            format!("hostpage/cell/{cell}/value 0.5"),
            format!("hostpage/cell/{cell}/text {}", cell + 1),
            format!("hostpage/cell/{cell}/enabled 1"),
            format!("hostpage/cell/{cell}/set 0"),
        ]);
    }
    lines.extend(["hostpage/set/selected 0".to_string(), "hostpage/row 0".into(), "hostpage/cell/selected 0".into()]);
    lines.join("\n") + "\n"
}

#[test]
fn mini_pages_on_encoders_1_to_8_and_the_page_as_a_notification() {
    let mut rig = Rig::host_grid();
    rig.advance(1500);
    let cells = |line: &str| line.chars().collect::<Vec<_>>().chunks(7).map(|c| c.iter().collect::<String>().trim_end().to_string()).collect::<Vec<_>>();
    // An 8-column page: no new show; the page and the row as a notification
    rig.app.update_model(&mini_report(1));
    rig.advance(30);
    let (top, _) = rig.display();
    assert!(top.contains("Mini 1 P2/3 - Bank 1 R1/1"), "{top}");
    // Then all 8 columns are cells (the context buttons nowhere)
    rig.advance(1500);
    let (top, bottom) = rig.display();
    assert_eq!(cells(&top), [">Pot 1", "Pot 2", "Pot 3", "Pot 4", "Pot 5", "Pot 6", "Pot 7", "Pot 8"], "{top}");
    assert_eq!(cells(&bottom), ["1", "2", "3", "4", "5", "6", "7", "8"], "{bottom}");
    rig.backend.take_calls();
    // Encoders 1-8: the cells 0-7
    for knob in 0..8 {
        rig.knob(knob, 1);
    }
    rig.advance(30);
    assert_eq!(rig.host_commands(), (0..8).map(|cell| turn(cell, 1, Resolution::Normal)).collect::<Vec<_>>());
    // The encoder: one row a page, so the next page; its report is notified again
    rig.encoder(1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 2 })]);
    rig.app.update_model(&mini_report(2));
    rig.advance(30);
    let (top, _) = rig.display();
    assert!(top.contains("Mini 2 P3/3 - Bank 2 R1/1"), "{top}");
    // Back to a 6-column page: encoders 2-7, the page and the row in columns 1 and 8
    rig.app.update_model(&grid_report(1, 0, 1));
    rig.advance(1500);
    let (top, _) = rig.display();
    assert_eq!(cells(&top), ["Chain", "Wave", ">Trnsp", "Tune", "Volume", "Cutoff", "Rsonnc", "P1/2"], "{top}");
    rig.knob(0, 1);
    rig.knob(7, 1);
    rig.advance(30);
    assert!(rig.host_commands().iter().all(|c| !c.contains("HostPageShow")) && rig.host_commands().is_empty());
}

/// A host page of zynthian's controller screens (doc/HOST_PAGE_PLAN.md §3.9): 4 columns, 4 rows
/// (a screen a row; screen 1 has 2 controllers), the control sets the paging window of
/// `set_rows` rows; pages Chain, Helm 1-4, Helm 5-8. Cell c: `C{c}`, text `T{c}`.
fn screens_report(set_rows: usize, row: usize) -> String {
    let sets = 4 / set_rows;
    let mut lines = vec![
        "hostpage/epoch 1".to_string(),
        "hostpage/exists 1".into(),
        "hostpage/columns 4".into(),
        "hostpage/rows 4".into(),
        "hostpage/page/count 3".into(),
        "hostpage/page/0/name Chain".into(),
        "hostpage/page/1/name Helm".into(),
        "hostpage/page/2/name Helm 2".into(),
        "hostpage/page/selected 1".into(),
        format!("hostpage/set/count {sets}"),
    ];
    for s in 0..sets {
        lines.push(format!("hostpage/set/{s}/name Win {}", s + 1));
    }
    for cell in 0..16 {
        let set = cell / 4 / set_rows;
        let kind = if cell == 6 || cell == 7 { 0 } else { 1 };
        lines.extend([
            format!("hostpage/cell/{cell}/kind {kind}"),
            format!("hostpage/cell/{cell}/name C{cell}"),
            format!("hostpage/cell/{cell}/value 0.5"),
            format!("hostpage/cell/{cell}/text T{cell}"),
            format!("hostpage/cell/{cell}/enabled {}", (kind != 0) as i32),
            format!("hostpage/cell/{cell}/set {set}"),
        ]);
    }
    lines.extend([format!("hostpage/set/selected {}", row / set_rows), format!("hostpage/row {row}"), format!("hostpage/cell/selected {}", row * 4)]);
    lines.join("\n") + "\n"
}

#[test]
fn screen_pages_on_encoders_1_to_8_the_active_set() {
    let mut rig = Rig::host_grid();
    rig.advance(1500);
    let cells = |line: &str| line.chars().collect::<Vec<_>>().chunks(7).map(|c| c.iter().collect::<String>().trim_end().to_string()).collect::<Vec<_>>();
    // Paging 8: a set of two rows (rows 2 and 3): the set as a notification, then the 8 cells
    rig.app.update_model(&screens_report(2, 2));
    rig.advance(30);
    let (top, _) = rig.display();
    assert!(top.contains("Helm P2/3 - Win 2 R2/2"), "{top}");
    rig.advance(1500);
    let (top, bottom) = rig.display();
    assert_eq!(cells(&top), [">C8", "C9", "C10", "C11", "C12", "C13", "C14", "C15"], "{top}");
    assert_eq!(cells(&bottom), ["T8", "T9", "T10", "T11", "T12", "T13", "T14", "T15"], "{bottom}");
    rig.backend.take_calls();
    // Encoders 1-4: the upper row (cells 8-11), 5-8 the lower row (12-15)
    for knob in 0..8 {
        rig.knob(knob, 1);
    }
    rig.advance(30);
    assert_eq!(rig.host_commands(), (8..16).map(|cell| turn(cell, 1, Resolution::Normal)).collect::<Vec<_>>());
    // The encoder: the sets, at the last the next page
    rig.encoder(-1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSet { set: 0 })]);
    rig.encoder(1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPagePage { end: PageEnd::First, page: 2 })]);
    // The first set: the empty places 6, 7 blank and no turn
    rig.app.update_model(&screens_report(2, 0));
    rig.advance(1500);
    let (top, _) = rig.display();
    assert_eq!(cells(&top), [">C0", "C1", "C2", "C3", "C4", "C5", "", ""], "{top}");
    rig.backend.take_calls();
    rig.knob(6, 1);
    rig.advance(30);
    assert!(rig.host_commands().is_empty());

    // Paging 4: a set a row; encoders 1-4 its cells, 5-8 nothing (blank)
    rig.app.update_model(&screens_report(1, 3));
    rig.advance(1500);
    let (top, _) = rig.display();
    assert_eq!(cells(&top), [">C12", "C13", "C14", "C15", "", "", "", ""], "{top}");
    rig.backend.take_calls();
    rig.knob(0, 1);
    rig.knob(4, 1);
    rig.advance(30);
    assert_eq!(rig.host_commands(), [turn(12, 1, Resolution::Normal)]);
    rig.encoder(-1);
    assert_eq!(rig.host_commands(), [cmd_text(Cmd::HostPageSet { set: 2 })]);

    // Back to a 6-column page: encoders 2-7 as before, no new show
    rig.app.update_model(&grid_report(1, 0, 1));
    rig.advance(1500);
    let (top, _) = rig.display();
    assert_eq!(cells(&top), ["Chain", "Wave", ">Trnsp", "Tune", "Volume", "Cutoff", "Rsonnc", "P1/2"], "{top}");
    assert!(rig.host_commands().is_empty());
}
