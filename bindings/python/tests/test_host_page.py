# Copyright (c) 2026 Hannes Janetzek
# Licensed under LGPLv3 - http://www.gnu.org/licenses/lgpl-3.0.txt
"""The simulated host pages (dbm_host/host_page.py, doc/HOST_PAGE_PLAN.md): the value math, the
layout and reports, the commands with their epochs, and end to end with the Maschine JAM in the
core: the JAM's input moves the host's (screen's) selection, a change on the screen moves the
JAM's highlight."""

import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

from dbm_host import Bridge, HostPages, HostPageView, SimDaw  # noqa: E402
from dbm_host.host_page import KIND_EMPTY, KIND_FADER, KIND_LIST, KIND_TOGGLE, KIND_TRIGGER, Control  # noqa: E402
from drivenbymoss import protocol  # noqa: E402

M = protocol.Msg
JAM = "72F32A83-A697-446B-9016-64AA3F9476E4"


def daw_with_pages():
    daw = SimDaw().build(tracks=[("Synth", "INSTRUMENT"), ("Drums", "INSTRUMENT"), ("Vocals", "AUDIO")], scenes=4)
    daw.tracks[0].select()
    daw.host_pages = HostPages(daw)
    return daw


class ControlTest(unittest.TestCase):

    def test_detents_and_travel(self):
        cutoff = Control("Cutoff", 2000.0, 20, 20000)
        cutoff.nudge(1)
        self.assertAlmostEqual(cutoff.value, 2000 + 199.8)
        cutoff.turn_travel(127)
        self.assertEqual(cutoff.value, 20000)
        wave = Control("Wave", 2, labels=["Sine", "Triangle", "Saw", "Square", "Noise"])
        self.assertEqual((wave.kind, wave.steps, wave.text), (KIND_LIST, 5, "Saw"))
        wave.nudge(1)
        self.assertEqual(wave.text, "Square")
        # A strip's travel: an item per quarter of the strip (5 items)
        wave.turn_travel(-20)
        self.assertEqual(wave.text, "Square")
        wave.turn_travel(-12)
        self.assertEqual(wave.text, "Saw")
        wave.press()
        wave.press()
        wave.press()
        self.assertEqual(wave.text, "Sine", "a press steps and wraps")
        sync = Control("Sync", 0, 0, 1, toggle=True)
        self.assertEqual(sync.kind, KIND_TOGGLE)
        sync.press()
        self.assertEqual(sync.text, "On")
        panic = Control("Panic", 0, 0, 1, trigger=True)
        panic.press()
        self.assertEqual((panic.kind, panic.fired), (KIND_TRIGGER, 1))
        level = Control("Level", -6.0, -60, 6)
        level.nudge(5)
        level.reset()
        self.assertEqual((level.kind, level.value), (KIND_FADER, -6.0))


class ViewTest(unittest.TestCase):

    def report(self, view):
        out = {}
        view.report(lambda k, v: out.__setitem__(k, v))
        return out

    def test_layout_reports_and_commands(self):
        daw = daw_with_pages()
        view = HostPageView(daw.host_pages)
        self.assertEqual(self.report(view), {}, "nothing while not shown")
        view.show(8, protocol.HostPageLayout.DEFAULT, True, lambda: None)
        out = self.report(view)
        self.assertEqual((out[M.HOST_PAGE_COLUMNS], out[M.HOST_PAGE_ROWS], out[M.HOST_PAGE_COUNT]), (8, 6, 2))
        self.assertEqual(out[M.HOST_PAGE_TITLE], "Host · Synth")
        self.assertEqual([out[M.HOST_SECTION_NAME | s << 16] for s in range(out[M.HOST_SECTION_COUNT])], ["Chain", "Helm", "Reverb"])
        # Row 0: the chain's Mixer (cells 0-3), Helm's Osc 1 (cells 4-7)
        self.assertEqual([out[M.HOST_CELL_NAME | c << 16] for c in range(8)], ["Level", "Balance", "Mute", "Solo", "Wave", "Transpose", "Tune", "Volume"])
        self.assertEqual((out[M.HOST_CELL_KIND | 4 << 16], out[M.HOST_CELL_TEXT | 4 << 16], out[M.HOST_CELL_STEPS | 4 << 16]), (KIND_LIST, "Saw", 5))
        self.assertEqual((out[M.HOST_CELL_SET | 4 << 16], out[M.HOST_CELL_COLOR | 4 << 16]), (1, (255, 80, 0)))
        self.assertEqual((out[M.HOST_SET_SELECTED], out[M.HOST_PAGE_ROW], out[M.HOST_CELL_SELECTED], out[M.HOST_SECTION_SELECTED]), (0, 0, 0, 0))
        epoch = out[M.HOST_PAGE_EPOCH]

        # A press selects the page and the controller on the screen, and acts (a toggle switches)
        view.press(2, epoch, True)
        mute = daw.host_pages.pages()[0][1].controls[2]
        self.assertEqual(mute.value, 1)
        view.press(13, epoch, True)
        self.assertEqual((daw.host_pages.screen.page, daw.host_pages.screen.slot), (3, 1))
        out = self.report(view)
        self.assertEqual((out[M.HOST_SET_SELECTED], out[M.HOST_PAGE_ROW], out[M.HOST_CELL_SELECTED]), (3, 1, 13))
        # Rows keep the half; sets, sections, pages
        view.select_row(2)
        self.assertEqual(daw.host_pages.screen.page, 5)
        view.select_section(2)
        self.assertEqual(daw.host_pages.pages()[daw.host_pages.screen.page][0], 2)
        view.select_window(0)
        view.select_set(1)
        self.assertEqual(daw.host_pages.screen.page, 1)
        # Turns: the strip's travel and the encoder's detent
        transpose = daw.host_pages.pages()[1][1].controls[1]
        view.turn(5, epoch, protocol.TurnUnit.DETENT, False, 3)
        self.assertEqual(transpose.text, "3 st")
        view.reset(5, epoch)
        self.assertEqual(transpose.text, "0 st")

        # Another chain (another track selected): a new epoch, the old one's commands are dropped
        daw.tracks[1].select()
        out = self.report(view)
        self.assertEqual(out[M.HOST_PAGE_TITLE], "Host · Drums")
        self.assertNotEqual(out[M.HOST_PAGE_EPOCH], epoch)
        view.turn(5, epoch, protocol.TurnUnit.DETENT, False, 3)
        self.assertEqual(view.dropped, 1)

        # A narrow surface: one page a row (grid4x6)
        view.show(6, protocol.HostPageLayout.DEFAULT, True, lambda: None)
        out = self.report(view)
        self.assertEqual(out[M.HOST_PAGE_COLUMNS], 4)

    def test_grid_layout(self):
        daw = daw_with_pages()
        pages = daw.host_pages
        view = HostPageView(pages)
        view.show(6, protocol.HostPageLayout.GRID, True, lambda: None)
        out = self.report(view)
        # The Chain section: one row of 4 (Mixer), page "Chain"; Helm: 38 controllers in 7 rows,
        # pages "Helm 1" (6 rows) and "Helm 2"; Reverb: 6 controllers in one row
        self.assertEqual((out[M.HOST_PAGE_COLUMNS], out[M.HOST_PAGE_COUNT]), (6, 4))
        self.assertEqual([out[M.HOST_PAGE_NAME | p << 16] for p in range(4)], ["Chain", "Helm 1", "Helm 2", "Reverb"])
        self.assertEqual((out[M.HOST_SET_COUNT], out[M.HOST_SET_NAME], out[M.HOST_SET_SELECTED], out[M.HOST_PAGE_ROW]), (1, "Chain", 0, 0))
        self.assertEqual([out[M.HOST_CELL_NAME | c << 16] for c in range(6)], ["Level", "Balance", "Mute", "Solo", "", ""])
        self.assertEqual(out[M.HOST_CELL_SELECTED], 0)
        # The Helm page: rows of 6 across Helm's zynthian pages, one set per row
        view.select_window(1)
        out = self.report(view)
        self.assertEqual((out[M.HOST_PAGE_SELECTED], out[M.HOST_SET_COUNT], out[M.HOST_SET_SELECTED]), (1, 6, 0))
        self.assertEqual([out[M.HOST_SET_NAME | r << 16] for r in range(2)], ["Helm 1", "Helm 2"])
        self.assertEqual([out[M.HOST_CELL_NAME | c << 16] for c in range(6, 12)], ["Tune", "Volume", "Cutoff", "Resonance", "Drive", "Style"])
        self.assertEqual([out[M.HOST_CELL_SET | c << 16] for c in (0, 6, 35)], [0, 1, 5])
        epoch = out[M.HOST_PAGE_EPOCH]
        # A row (set) selects its first controller on the screen; a turn of cell 7 (Volume of Osc 2)
        view.select_set(1)
        self.assertEqual((pages.screen.page, pages.screen.slot), (2, 2))
        out = self.report(view)
        self.assertEqual((out[M.HOST_SET_SELECTED], out[M.HOST_PAGE_ROW], out[M.HOST_CELL_SELECTED]), (1, 1, 6))
        volume = pages.pages()[2][1].controls[3]
        view.turn(7, epoch, protocol.TurnUnit.DETENT, False, 10)
        self.assertEqual(volume.text, "80 %")
        view.press(9, epoch, True)
        self.assertEqual((pages.screen.page, pages.screen.slot), (3, 1))
        # The previous page on its last row; the next page on its first
        view.select_window(0, last=True)
        self.assertEqual(self.report(view)[M.HOST_PAGE_SELECTED], 0)
        view.select_window(2, last=True)
        out = self.report(view)
        self.assertEqual((out[M.HOST_PAGE_SELECTED], out[M.HOST_SET_COUNT], out[M.HOST_SET_SELECTED]), (2, 1, 0))
        view.select_window(1, last=True)
        out = self.report(view)
        self.assertEqual((out[M.HOST_PAGE_SELECTED], out[M.HOST_SET_SELECTED]), (1, 5))
        # Back to the default layout: a new epoch
        view.show(8, protocol.HostPageLayout.DEFAULT, True, lambda: None)
        self.assertNotEqual(self.report(view)[M.HOST_PAGE_EPOCH], epoch)


class MiniTest(unittest.TestCase):
    """The opt-in Mini section: host pages of 8 columns, a Mini page a row, its context buttons
    after the grid block."""

    def report(self, view):
        out = {}
        view.report(lambda k, v: out.__setitem__(k, v))
        return out

    def test_mini_rows_and_context_buttons(self):
        daw = SimDaw().build(tracks=[("Synth", "INSTRUMENT")], scenes=4)
        daw.tracks[0].select()
        pages = HostPages(daw, mini_pages=10)
        view = HostPageView(pages)
        view.show(6, protocol.HostPageLayout.GRID, True, lambda: None, 6)
        out = self.report(view)
        self.assertEqual([out[M.HOST_PAGE_NAME | p << 16] for p in range(out[M.HOST_PAGE_COUNT])], ["Chain", "Helm 1", "Helm 2", "Mini 1", "Mini 2", "Reverb"])
        self.assertEqual((out[M.HOST_PAGE_COLUMNS], out[M.HOST_PAGE_ROWS]), (6, 6))
        # Mini 1: 6 rows of 8 cells, the 4 context buttons of each row after the grid block
        view.select_window(3)
        out = self.report(view)
        self.assertEqual((out[M.HOST_PAGE_COLUMNS], out[M.HOST_PAGE_ROWS], out[M.HOST_SET_COUNT]), (8, 6, 6))
        self.assertEqual([out[M.HOST_SET_NAME | r << 16] for r in range(2)], ["Mini 1", "Mini 2"])
        self.assertEqual([out[M.HOST_CELL_NAME | c << 16] for c in (0, 7, 8, 15)], ["P1 Pot 1", "", "P2 Pot 1", "P2 Pot 8"], "pot 8 of every third page a gap")
        self.assertEqual((out[M.HOST_CELL_KIND | 7 << 16], out[M.HOST_CELL_SET | 7 << 16]), (KIND_EMPTY, 0))
        self.assertEqual([out[M.HOST_CELL_NAME | c << 16] for c in (48, 51, 52, 71)], ["P1 Btn 1", "P1 Btn 4", "P2 Btn 1", "P6 Btn 4"])
        self.assertEqual([out[M.HOST_CELL_SET | c << 16] for c in (48, 52, 71)], [0, 1, 5])
        self.assertEqual((out[M.HOST_CELL_KIND | 48 << 16], out[M.HOST_CELL_KIND | 49 << 16]), (KIND_TRIGGER, KIND_TOGGLE))
        self.assertNotIn(M.HOST_CELL_NAME | 72 << 16, out)
        self.assertEqual((out[M.HOST_SET_SELECTED], out[M.HOST_CELL_SELECTED]), (0, 0))
        epoch = out[M.HOST_PAGE_EPOCH]
        # A pot of row 2 (cell 2 · 8 + 6): selected on the screen; a context button acts only
        view.press(22, epoch, True)
        self.assertEqual((pages.screen.page, pages.screen.slot), (14, 6))
        toggle = pages.pages()[14][1].buttons[1]
        view.press(48 + 2 * 4 + 1, epoch, True)
        self.assertEqual((toggle.value, pages.screen.slot), (1, 6))
        out = self.report(view)
        self.assertEqual((out[M.HOST_SET_SELECTED], out[M.HOST_CELL_SELECTED], out[M.HOST_CELL_ON | 57 << 16]), (2, 22, True))
        # A trigger (button 1) is on while held
        self.assertFalse(out[M.HOST_CELL_ON | 56 << 16])
        view.press(56, epoch, True)
        self.assertTrue(self.report(view)[M.HOST_CELL_ON | 56 << 16])
        view.press(56, epoch, False)
        self.assertFalse(self.report(view)[M.HOST_CELL_ON | 56 << 16])
        view.turn(23, epoch, protocol.TurnUnit.DETENT, False, 10)
        self.assertEqual(pages.pages()[14][1].controls[7].text, "60 %")
        # Mini 2: 4 rows; the cells beyond (32 + 16 = 48) reported empty
        view.select_window(4)
        out = self.report(view)
        self.assertEqual((out[M.HOST_PAGE_ROWS], out[M.HOST_SET_COUNT], out[M.HOST_CELL_NAME | 32 << 16]), (4, 4, "P7 Btn 1"))
        self.assertEqual({out[M.HOST_CELL_KIND | c << 16] for c in range(48, 72)}, {KIND_EMPTY})
        # A show of one row: a Mini page a host page
        view.show(6, protocol.HostPageLayout.GRID, True, lambda: None, 1)
        out = self.report(view)
        self.assertEqual(out[M.HOST_PAGE_COUNT], 4 + 10)
        self.assertEqual((out[M.HOST_PAGE_COLUMNS], out[M.HOST_PAGE_ROWS], out[M.HOST_CELL_NAME | 8 << 16]), (8, 1, "P7 Btn 1"))

    def test_screen_pages_with_the_paging_window_as_the_set(self):
        daw = SimDaw().build(tracks=[("Synth", "INSTRUMENT")], scenes=4)
        daw.tracks[0].select()
        pages = HostPages(daw, screen_paging=8)
        view = HostPageView(pages)
        view.show(6, protocol.HostPageLayout.GRID, True, lambda: None, 6)
        out = self.report(view)
        # Helm's 11 pages: host pages of 4 + 4 + 3 rows; the Chain one row
        self.assertEqual([out[M.HOST_PAGE_NAME | p << 16] for p in range(out[M.HOST_PAGE_COUNT])], ["Chain", "Helm 1-4", "Helm 5-8", "Helm 9-11", "Reverb"])
        self.assertEqual((out[M.HOST_PAGE_COLUMNS], out[M.HOST_PAGE_ROWS], out[M.HOST_SET_COUNT]), (4, 1, 1))
        view.select_window(1)
        out = self.report(view)
        self.assertEqual((out[M.HOST_PAGE_COLUMNS], out[M.HOST_PAGE_ROWS], out[M.HOST_SET_COUNT]), (4, 4, 2))
        self.assertEqual([out[M.HOST_SET_NAME | i << 16] for i in range(2)], ["Osc 1 / Osc 2", "Filter / Filter env"])
        self.assertEqual([out[M.HOST_CELL_NAME | c << 16] for c in (0, 3, 4, 8, 15)], ["Wave", "Volume", "Wave", "Cutoff", "Release"])
        self.assertEqual([out[M.HOST_CELL_SET | c << 16] for c in (0, 7, 8, 15)], [0, 0, 1, 1])
        self.assertEqual((out[M.HOST_SET_SELECTED], out[M.HOST_PAGE_ROW], out[M.HOST_CELL_SELECTED]), (0, 0, 0))
        # The second set: its first row (Filter)
        view.select_set(1)
        out = self.report(view)
        self.assertEqual((out[M.HOST_SET_SELECTED], out[M.HOST_PAGE_ROW], pages.screen.page), (1, 2, 3))
        # Helm 9-11: Arpeggiator, Mod wheel and Master (2 controllers each, the gaps empty places
        # of their set); the last set one row
        view.select_window(3)
        out = self.report(view)
        self.assertEqual((out[M.HOST_PAGE_ROWS], out[M.HOST_SET_COUNT]), (3, 2))
        self.assertEqual((out[M.HOST_CELL_KIND | 6 << 16], out[M.HOST_CELL_SET | 6 << 16], out[M.HOST_CELL_NAME | 8 << 16]), (KIND_EMPTY, 0, "Volume"))
        self.assertEqual((out[M.HOST_CELL_SET | 11 << 16], out[M.HOST_SET_NAME | 1 << 16]), (1, "Master"))
        # Paging 4: a set a row
        pages.screen_paging = 4
        view.select_window(1)
        out = self.report(view)
        self.assertEqual(out[M.HOST_SET_COUNT], 4)
        self.assertEqual([out[M.HOST_CELL_SET | c << 16] for c in (0, 4, 8, 15)], [0, 1, 2, 3])


class EndToEndTest(unittest.TestCase):
    """The JAM in the core with the simulated host pages."""

    def setUp(self):
        self.daw = daw_with_pages()
        self.bridge = Bridge(self.daw, JAM, tempfile.mkdtemp(prefix="dbm-host-page-"), "Bitwig Studio 5.3")
        self.addCleanup(self.bridge.close)
        self.bridge.start()
        self.bridge.wait_for_startup()
        self.bridge.advance(1100)

    def cc(self, control, value):
        self.bridge.receive(bytes([0xB0, control, value]))

    def pad(self, x, y):
        note = 36 + (7 - y) * 8 + x
        self.bridge.receive(bytes([0x90, note, 127]))
        self.bridge.receive(bytes([0x80, note, 0]))

    def led(self, x, y):
        """The last color of a pad of the grid (x, y from the top left)."""
        note = 36 + (7 - y) * 8 + x
        return next((m[2] for m in reversed(self.bridge.midi_out) if len(m) == 3 and m[0] & 0xF0 == 0x90 and m[1] == note), None)

    def host_commands(self):
        log = [(c.full_command, c.value) for c in self.bridge.commands.log if c.processor == "hostpage"]
        self.bridge.commands.log.clear()
        return log

    def test_shared_selection(self):
        pages = self.daw.host_pages
        self.bridge.commands.log.clear()
        # Select + CONTROL: no Electra, so the host's pages in the Grid layout, 6 rows of 6 cells
        for control, value in ((50, 127), (39, 127), (39, 0), (50, 0)):
            self.cc(control, value)
        self.bridge.advance(200)
        self.assertIn("Surface: Host", self.bridge.notifications)
        self.assertEqual(self.host_commands(), [("show/6/6/6/1/grid", 1)])
        # The Chain page (one row: Level, Balance, Mute, Solo) in pad columns 2-7; the selected
        # cell (Level) pale (NI's palette: the levels of a hue are consecutive); columns 1 and 8 off
        balance = self.led(2, 1)
        self.assertEqual(self.led(1, 1), balance + 1, "the selected cell")
        self.assertEqual((self.led(0, 1) or 0, self.led(7, 1) or 0), (0, 0))

        # The main encoder: the next row is Helm's first page (its first row: Osc 1's Wave
        # selected, the other rows a level lower)
        self.cc(57, 1)
        self.bridge.advance(100)
        self.assertEqual(self.host_commands(), [("page/first", 1)])
        self.assertEqual((pages.screen.page, pages.screen.slot), (1, 0))
        osc = self.led(2, 1)
        self.assertEqual((self.led(1, 1), self.led(2, 2)), (osc + 1, osc - 1))

        # A press on cell 8 (row 1, column 2: pad 4 of grid row 3): the host's screen selects its
        # controller; the JAM shows what the host reports
        self.pad(3, 2)
        self.bridge.advance(100)
        self.assertEqual([(c.split("/")[:3], v) for c, v in self.host_commands()], [(["cell", "8", "press"], 1), (["cell", "8", "press"], 0)])
        self.assertEqual((pages.screen.page, pages.screen.slot), (3, 0))
        self.assertEqual((self.led(3, 2), self.led(2, 2), self.led(2, 1)), (osc + 1, osc, osc - 1), "row 1 active, Cutoff selected")

        # The screen changes the selection (zynthian's own encoders): the JAM follows
        pages.select_on_screen(1)
        self.bridge.advance(100)
        self.assertEqual((self.led(1, 1), self.led(2, 1), self.led(2, 2)), (osc + 1, osc, osc - 1))

        # Strip 2 (column 0 of the active row: Osc 1's Wave) by its travel; strips 1 and 8 nothing
        wave = pages.pages()[1][1].controls[0]
        self.assertEqual(wave.text, "Saw")
        for touch, fader in ((21, 9), (20, 8), (27, 15)):
            self.cc(touch, 127)
            for position in (30, 50, 70, 90):
                self.cc(fader, position)
                self.bridge.advance(30)
            self.cc(touch, 0)
        self.bridge.advance(100)
        self.assertEqual(wave.text, "Square", "up by the travel")
        commands = self.host_commands()
        self.assertEqual({c.split("/")[1] for c, _ in commands if c.startswith("cell/")}, {"0"}, commands)

        # The main encoder back: the Chain's last row
        self.cc(57, 127)
        self.bridge.advance(100)
        self.assertEqual(self.host_commands(), [("page/last", 0)])
        self.assertEqual(pages.screen.page, 0)

        # The next page (PAGE RIGHT): Helm 1 again
        self.cc(93, 127)
        self.cc(93, 0)
        self.bridge.advance(100)
        self.assertEqual(pages.screen.page, 1)
        self.assertEqual(self.bridge.core_errors(), [])

    def test_host_page_strips_in_the_grid_layout(self):
        pages = self.daw.host_pages
        self.bridge.commands.log.clear()
        # CONTROL twice: the device parameters, then the host page strips (the Grid layout)
        for _ in range(2):
            self.cc(39, 127)
            self.cc(39, 0)
            self.bridge.advance(60)
        self.bridge.advance(100)
        self.assertEqual(self.host_commands(), [("show/6/1/6/1/grid", 1)])
        # Strip 2 is column 0 of the active row: the Chain's Level
        level = pages.pages()[0][1].controls[0]
        before = level.value
        self.cc(21, 127)
        for position in (30, 60, 90):
            self.cc(9, position)
            self.bridge.advance(30)
        self.cc(21, 0)
        self.bridge.advance(100)
        self.assertGreater(level.value, before)
        self.host_commands()
        # The encoder: the next row is Helm's first page (the Chain has one row), then its next row
        for _ in range(2):
            self.cc(57, 1)
            self.bridge.advance(100)
        self.assertEqual(self.host_commands(), [("page/first", 1), ("set", 1)])
        self.assertEqual((pages.screen.page, pages.screen.slot), (2, 2))
        # Back twice: the first row of Helm, then the Chain's last row
        for _ in range(2):
            self.cc(57, 127)
            self.bridge.advance(100)
        self.assertEqual(self.host_commands(), [("set", 0), ("page/last", 0)])
        self.assertEqual((pages.screen.page, pages.screen.slot), (0, 0))
        self.assertEqual(self.bridge.core_errors(), [])



class MiniEndToEndTest(unittest.TestCase):
    """The JAM's full surface on the opt-in Mini section: 8-column pages in pad columns 1-8,
    the active row's context buttons in grid row 8."""

    cc, pad, led, host_commands = EndToEndTest.cc, EndToEndTest.pad, EndToEndTest.led, EndToEndTest.host_commands

    def setUp(self):
        self.daw = SimDaw().build(tracks=[("Synth", "INSTRUMENT")], scenes=4)
        self.daw.tracks[0].select()
        self.daw.host_pages = HostPages(self.daw, mini_pages=10)
        self.bridge = Bridge(self.daw, JAM, tempfile.mkdtemp(prefix="dbm-host-page-mini-"), "Bitwig Studio 5.3")
        self.addCleanup(self.bridge.close)
        self.bridge.start()
        self.bridge.wait_for_startup()
        self.bridge.advance(1100)

    def test_mini_pages_on_the_full_surface(self):
        pages = self.daw.host_pages
        self.bridge.commands.log.clear()
        for control, value in ((50, 127), (39, 127), (39, 0), (50, 0)):
            self.cc(control, value)
        self.bridge.advance(200)
        self.assertEqual(self.host_commands(), [("show/6/6/6/1/grid", 1)])
        self.assertEqual((self.led(0, 1) or 0, self.led(7, 1) or 0), (0, 0), "a 6-column page: pad columns 2-7")
        # PAGE RIGHT three times: Mini 1 (8 columns, 6 rows), no new show
        for _ in range(3):
            self.cc(93, 127)
            self.cc(93, 0)
            self.bridge.advance(100)
        self.assertEqual([c for c, _ in self.host_commands()], ["page/first"] * 3)
        self.assertEqual(pages.screen.page, 12)
        self.assertNotEqual(self.led(0, 1) or 0, 0, "pad column 1")
        self.assertNotEqual(self.led(7, 2) or 0, 0, "pad column 8 (Mini 2's pot 8)")
        self.assertNotEqual(self.led(0, 0) or 0, 0, "row 1 the page list")
        self.assertNotEqual(self.led(3, 7) or 0, 0, "the context buttons")
        self.assertEqual(self.led(4, 7) or 0, 0, "pads 5-8 of row 8 dark")
        # The encoder: the next row (Mini 2); its second context button toggles (both edges)
        self.cc(57, 1)
        self.bridge.advance(100)
        self.assertEqual(self.host_commands(), [("set", 1)])
        self.pad(1, 7)
        self.bridge.advance(100)
        self.assertEqual([(c.split("/")[:3], v) for c, v in self.host_commands()], [(["cell", "53", "press"], 1), (["cell", "53", "press"], 0)])
        self.assertEqual(pages.pages()[13][1].buttons[1].value, 1)
        # Strip 1 is pot 1 of the active row (cell 8)
        self.cc(20, 127)
        for position in (30, 50, 70):
            self.cc(8, position)
            self.bridge.advance(30)
        self.cc(20, 0)
        self.bridge.advance(100)
        self.assertEqual({c.split("/")[1] for c, _ in self.host_commands() if c.startswith("cell/")}, {"8"})
        self.assertEqual(self.bridge.core_errors(), [])


class ScreenPagesEndToEndTest(unittest.TestCase):
    """The JAM's full surface on the opt-in screen pages (4 × 4, a zynthian page a row, the
    paging window of 8 the set): pad columns 1-4, strips 1-8 the set's two rows."""

    cc, pad, led, host_commands = EndToEndTest.cc, EndToEndTest.pad, EndToEndTest.led, EndToEndTest.host_commands

    def setUp(self):
        self.daw = SimDaw().build(tracks=[("Synth", "INSTRUMENT")], scenes=4)
        self.daw.tracks[0].select()
        self.daw.host_pages = HostPages(self.daw, screen_paging=8)
        self.bridge = Bridge(self.daw, JAM, tempfile.mkdtemp(prefix="dbm-host-page-screens-"), "Bitwig Studio 5.3")
        self.addCleanup(self.bridge.close)
        self.bridge.start()
        self.bridge.wait_for_startup()
        self.bridge.advance(1100)

    def test_screen_pages_on_the_full_surface(self):
        pages = self.daw.host_pages
        self.bridge.commands.log.clear()
        for control, value in ((50, 127), (39, 127), (39, 0), (50, 0)):
            self.cc(control, value)
        self.bridge.advance(200)
        self.assertEqual(self.host_commands(), [("show/6/6/6/1/grid", 1)])
        # PAGE RIGHT: Helm 1-4 (4 columns), no new show
        self.cc(93, 127)
        self.cc(93, 0)
        self.bridge.advance(100)
        self.assertEqual([c for c, _ in self.host_commands()], ["page/first"])
        self.assertEqual(pages.screen.page, 1)
        for y in range(1, 5):
            self.assertNotEqual(self.led(0, y) or 0, 0, f"pad column 1, row {y}")
            self.assertEqual(self.led(4, y) or 0, 0, f"pad column 5, row {y}")
        # Strip 5 is the set's lower row's first cell (Osc 2's Wave, cell 4)
        self.cc(24, 127)
        for position in (30, 50, 70):
            self.cc(12, position)
            self.bridge.advance(30)
        self.cc(24, 0)
        self.bridge.advance(100)
        self.assertEqual({c.split("/")[1] for c, _ in self.host_commands() if c.startswith("cell/")}, {"4"})
        self.assertEqual(pages.pages()[2][1].controls[0].text, "Noise")
        # The encoder: the next set (rows 2-3), then the next page
        for _ in range(2):
            self.cc(57, 1)
            self.bridge.advance(100)
        self.assertEqual(self.host_commands(), [("set", 1), ("page/first", 2)])
        self.assertEqual(pages.screen.page, 5)
        self.assertEqual(self.bridge.core_errors(), [])


if __name__ == "__main__":
    unittest.main()
