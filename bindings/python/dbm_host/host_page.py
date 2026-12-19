# Copyright (c) 2026 Hannes Janetzek
# Licensed under LGPLv3 - http://www.gnu.org/licenses/lgpl-3.0.txt
"""The host's parameter pages, simulated (doc/HOST_PAGE_PLAN.md §3.4, §3.5, §12): a control grid
as zynthian's (zynthian-ui ``zyngui/zynthian_control_grid_data.py``) with a simulated **screen**.

The reference for the zynthian adapter: the same reports (``/hostpage/…``) and the same command
handling (``hostpage …``).

- **The content** (``HostPages``, shared by all bridges of a ``SimDaw``): a chain per track (the
  selected track is the shown chain), each with its sections (the chain's controllers, then the
  processors), each section with its pages of up to 4 controllers (``Control``: zynthian's zctrl
  kinds float, integer, list, toggle, trigger, with value texts).
- **The screen** (``HostPages.screen``): the selected page (a control set) and controller, as
  zynthian's screen shows them. It is the host's state: the JAM's input changes it through the
  commands, and ``select_on_screen`` changes it as zynthian's touch or its own encoders would.
  The core shows only what is reported, so the JAM follows either way.
- **The view of a bridge** (``HostPageView``): the layout for the shape and the layout of
  ``hostpage show``: ``default`` (8 columns: two pages a row, as ``grid8x6``; else one, as
  ``grid4x6``, the windows of 6 rows are the reported pages) or ``grid`` (zynthian's Grid layout:
  each section's controllers packed into rows of 6 cells, one control set per row, the rows of a
  section in pages of up to 6 rows), the reports and the commands. Cell commands of another epoch
  are dropped.
- **Mini sections** (opt-in, ``HostPages(daw, mini_pages=n)``; zynthian's Mini presets of the Lua
  sources, doc/HOST_PAGE_PLAN.md §3.8): a section of Mini pages (4 × 2 pots and 4 context
  buttons each). In the Grid layout a Mini page is **one row of 8 cells** (pot k = column k), so
  its host pages are 8 columns wide with one row per Mini page, up to the show's rows (at most 6:
  10 Mini pages are host pages of 6 + 4 rows; a show of 1 row, one Mini page a host page). The
  context buttons are cells after the grid block: ``columns * rows + row * 4 + k``, set = row.
  Cells which went away (a smaller page) are reported empty.
- **Screen pages** (opt-in, ``HostPages(daw, screen_paging=8)`` or ``4``; zynthian's new Grid,
  doc/HOST_PAGE_PLAN.md §3.9): in the Grid layout the sections which are not Mini sections show
  their zynthian pages **unpacked, a page a row of a 4 × 4 host page** (page i of the section on
  row i % 4 of host page i // 4, controller k in column k, a gap an empty cell). The control set
  is the **paging window**: ``screen_paging // 4`` rows (two while 8 controllers are paged, the
  rows 0-1 and 2-3; one with 4), the Chain's pages always one row a set (as zynthian's chain
  controllers, which are not paged). ``HostCellSet`` = row // rows of a set, the empty places
  too.
- **Value math** (the host's): an encoder detent is zynthian's ``nudge`` (a list one item per
  click, floats by 1/100 of the range); a strip's travel moves the normalized value by
  delta/127 (fine: a tenth), stepped controllers accumulate and step at 1/(items - 1).
"""

from __future__ import annotations

import math
from dataclasses import dataclass, field
from typing import Callable

from drivenbymoss import protocol
from drivenbymoss.protocol import Cmd

M = protocol.Msg

# The cell kinds of /hostpage/cell/<c>/kind
KIND_EMPTY, KIND_FADER, KIND_LIST, KIND_TOGGLE, KIND_TRIGGER, KIND_RELATIVE, KIND_ACTION = range(7)
CELLS_PER_SET = 4
WINDOW_ROWS = 6
GRID_COLUMNS = 6
"""The cells of a row of the Grid layout."""
MINI_COLUMNS = 8
"""The cells of a Mini row (a Mini page's 4 × 2 pots)."""
MINI_BUTTONS = 4
"""The context buttons of a Mini page (cells after the grid block)."""
SCREEN_COLUMNS = SCREEN_ROWS = 4
"""A host page of zynthian's pages unpacked (screen pages): 4 pages of 4 controllers."""
TRAVEL = 127.0
FINE = 10.0

Color = tuple[int, int, int]


@dataclass
class Control:
    """A controller (a zctrl): a float, an integer, a list, a toggle or a trigger."""

    name: str
    value: float = 0.0
    minimum: float = 0.0
    maximum: float = 1.0
    labels: list[str] | None = None
    toggle: bool = False
    trigger: bool = False
    integer: bool = False
    unit: str = ""
    default: float | None = None
    fmt: Callable[[float], str] | None = None
    fired: int = 0
    """How often a trigger fired (tests)."""
    held: bool = False
    """A trigger held (pressed, not yet released)."""
    _travel: float = 0.0
    """The accumulated travel of a stepped controller."""

    def __post_init__(self):
        if self.labels:
            self.minimum, self.maximum = 0, len(self.labels) - 1
        if self.default is None:
            self.default = self.value

    @property
    def kind(self) -> int:
        if self.trigger:
            return KIND_TRIGGER
        if self.toggle:
            return KIND_TOGGLE
        if self.labels:
            return KIND_LIST
        return KIND_FADER

    @property
    def steps(self) -> int:
        if self.labels:
            return len(self.labels)
        if self.toggle:
            return 2
        if self.integer:
            return int(self.maximum - self.minimum) + 1
        return 0

    @property
    def fraction(self) -> float:
        span = self.maximum - self.minimum
        return 0.0 if span <= 0 else min(1.0, max(0.0, (self.value - self.minimum) / span))

    @property
    def text(self) -> str:
        if self.trigger:
            return "Fire"
        if self.toggle:
            return "On" if self.value > self.minimum else "Off"
        if self.labels:
            return self.labels[int(self.value)]
        if self.fmt is not None:
            return self.fmt(self.value)
        if self.integer:
            return f"{int(self.value)}{self.unit}"
        return f"{self.value:.3g}{self.unit}"

    @property
    def on(self) -> bool:
        """``HostCellOn``: a toggle by its value, a trigger while held (the core draws both by
        it, off dimmed)."""
        return (self.toggle and self.value > self.minimum) or (self.trigger and self.held)

    def set(self, value: float) -> None:
        value = min(self.maximum, max(self.minimum, value))
        self.value = float(round(value)) if self.integer or self.labels or self.toggle else value

    def nudge(self, delta: int, fine: bool = False) -> None:
        """An encoder detent (zynthian_controller.nudge): lists and integers by steps, toggles
        on (+) or off (-), floats by 1/100 of the range (fine: 1/1000)."""
        if self.trigger:
            return
        if self.toggle:
            self.set(self.maximum if delta > 0 else self.minimum)
        elif self.labels or self.integer:
            self.set(self.value + delta)
        else:
            self.set(self.value + delta * (self.maximum - self.minimum) / (1000.0 if fine else 100.0))
        self._travel = 0.0

    def turn_travel(self, delta: int, fine: bool = False) -> None:
        """A strip's travel: the normalized value by delta/127 (fine: a tenth); a stepped
        controller accumulates and steps at 1/(steps - 1) of the travel."""
        if self.trigger:
            return
        amount = delta / TRAVEL / (FINE if fine else 1.0)
        span = self.maximum - self.minimum
        steps = self.steps
        if steps > 1:
            if self._travel * amount < 0:
                self._travel = 0.0
            self._travel += amount
            step = 1.0 / (steps - 1)
            count = int(self._travel / step)
            if count:
                self._travel -= count * step
                self.set(self.value + count * span / (steps - 1))
        else:
            self.set(self.value + amount * span)

    def press(self) -> None:
        """A tap: a toggle switches, a trigger fires, a list steps to its next item (wrapping)."""
        if self.toggle:
            self.set(self.minimum if self.value > self.minimum else self.maximum)
        elif self.trigger:
            self.fired += 1
        elif self.labels:
            self.value = float((int(self.value) + 1) % len(self.labels))

    def reset(self) -> None:
        self.set(self.default)


@dataclass
class ControlPage:
    """A zynthian controller page: up to 4 controllers (None: a gap); a Mini page: 8 pots and
    its context buttons."""

    title: str
    controls: list[Control | None]
    buttons: list[Control | None] = field(default_factory=list)


@dataclass
class Processor:
    """A section: the chain's controllers or a processor, with its pages (``mini``: Mini pages,
    a row of 8 cells each in the Grid layout)."""

    name: str
    color: Color
    pages: list[ControlPage]
    mini: bool = False


@dataclass
class Chain:
    name: str
    sections: list[Processor]


def hz(value: float) -> str:
    return f"{value / 1000:.2f} kHz" if value >= 1000 else f"{value:.0f} Hz"


def ms(value: float) -> str:
    return f"{value / 1000:.2f} s" if value >= 1000 else f"{value:.0f} ms"


def db(value: float) -> str:
    return "-inf" if value <= -60 else f"{value:+.1f} dB"


def percent(value: float) -> str:
    return f"{value * 100:.0f} %"


def pan(value: float) -> str:
    return "C" if abs(value) < 0.005 else f"{'L' if value < 0 else 'R'}{abs(value) * 100:.0f}"


# Section colours (as zynthian's themes give each section its own)
CHAIN_COLOR = (200, 200, 200)
PALETTE = [(255, 80, 0), (0, 160, 255), (40, 220, 80), (230, 0, 160), (255, 200, 0), (140, 60, 255)]

WAVES = ["Sine", "Triangle", "Saw", "Square", "Noise"]


def chain_controllers() -> Processor:
    return Processor("Chain", CHAIN_COLOR, [ControlPage("Mixer", [Control("Level", -6.0, -60, 6, fmt=db), Control("Balance", 0.0, -1, 1, fmt=pan),
                                                                     Control("Mute", 0, 0, 1, toggle=True), Control("Solo", 0, 0, 1, toggle=True)])])


def synth_chain(name: str, synth: str) -> Chain:
    """A synth chain: the chain's controllers, a synth with 8 pages, a reverb with 2."""
    osc = lambda n, wave: ControlPage(f"Osc {n}", [Control("Wave", wave, labels=WAVES), Control("Transpose", 0, -24, 24, integer=True, unit=" st"),  # noqa: E731
                                                   Control("Tune", 0.0, -1, 1, fmt=lambda v: f"{v * 100:+.0f} ct"), Control("Volume", 0.7, fmt=percent)])
    synth_pages = [
        osc(1, 2), osc(2, 3),
        ControlPage("Filter", [Control("Cutoff", 2000.0, 20, 20000, fmt=hz), Control("Resonance", 0.3, fmt=percent),
                               Control("Drive", 0.0, fmt=percent), Control("Style", 0, labels=["12 dB", "24 dB", "Band", "High"])]),
        ControlPage("Filter env", [Control("Attack", 5.0, 0, 5000, fmt=ms), Control("Decay", 300.0, 0, 5000, fmt=ms),
                                   Control("Sustain", 0.5, fmt=percent), Control("Release", 400.0, 0, 5000, fmt=ms)]),
        ControlPage("Amp env", [Control("Attack", 2.0, 0, 5000, fmt=ms), Control("Decay", 600.0, 0, 5000, fmt=ms),
                                Control("Sustain", 0.8, fmt=percent), Control("Release", 800.0, 0, 5000, fmt=ms)]),
        ControlPage("LFO", [Control("Rate", 2.0, 0.05, 20, fmt=lambda v: f"{v:.2f} Hz"), Control("Depth", 0.2, fmt=percent),
                            Control("Wave", 0, labels=WAVES), Control("Sync", 1, 0, 1, toggle=True)]),
        ControlPage("Voices", [Control("Polyphony", 8, 1, 32, integer=True), Control("Glide", 0.0, 0, 2000, fmt=ms),
                               Control("Legato", 0, 0, 1, toggle=True), Control("Panic", 0, 0, 1, trigger=True)]),
        ControlPage("Unison", [Control("Voices", 1, 1, 8, integer=True), Control("Detune", 0.1, fmt=percent),
                               Control("Spread", 0.5, fmt=percent), Control("Mode", 0, labels=["Off", "Stack", "Spread"])]),
        ControlPage("Arpeggiator", [Control("On", 0, 0, 1, toggle=True), Control("Pattern", 0, labels=["Up", "Down", "Up/Down", "Random"]),
                                    Control("Octaves", 1, 1, 4, integer=True), Control("Gate", 0.5, fmt=percent)]),
        ControlPage("Mod wheel", [Control("Target", 0, labels=["Cutoff", "LFO depth", "Volume"]), Control("Amount", 0.5, fmt=percent), None, None]),
        ControlPage("Master", [Control("Volume", -3.0, -60, 6, fmt=db), Control("Pan", 0.0, -1, 1, fmt=pan), None, None]),
    ]
    reverb = [ControlPage("Room", [Control("Size", 0.6, fmt=percent), Control("Damping", 0.4, fmt=percent),
                                   Control("Width", 1.0, fmt=percent), Control("Wet", 0.25, fmt=percent)]),
              ControlPage("Mode", [Control("Freeze", 0, 0, 1, toggle=True), Control("Pre-delay", 20.0, 0, 200, fmt=ms), None, None])]
    return Chain(name, [chain_controllers(), Processor(synth, PALETTE[0], synth_pages), Processor("Reverb", PALETTE[1], reverb)])


def drum_chain(name: str) -> Chain:
    kit = [ControlPage("Kit", [Control("Kit", 1, labels=["Standard", "Room", "Power", "Electronic", "TR-808"]),
                               Control("Volume", 0.8, fmt=percent), Control("Reverb", 0.2, fmt=percent), Control("Chorus", 0.0, fmt=percent)])]
    comp = [ControlPage("Compressor", [Control("Threshold", -18.0, -60, 0, fmt=db), Control("Ratio", 4.0, 1, 20, fmt=lambda v: f"{v:.1f}:1"),
                                       Control("Attack", 10.0, 0, 200, fmt=ms), Control("Release", 120.0, 0, 2000, fmt=ms)])]
    return Chain(name, [chain_controllers(), Processor("FluidSynth", PALETTE[2], kit), Processor("Compressor", PALETTE[3], comp)])


def audio_chain(name: str) -> Chain:
    eq = [ControlPage("Low", [Control("Freq", 120.0, 20, 1000, fmt=hz), Control("Gain", 0.0, -18, 18, fmt=db), Control("Q", 0.7, 0.1, 10), None]),
          ControlPage("High", [Control("Freq", 6000.0, 1000, 20000, fmt=hz), Control("Gain", 0.0, -18, 18, fmt=db), Control("Q", 0.7, 0.1, 10),
                               Control("Bypass", 0, 0, 1, toggle=True)])]
    return Chain(name, [chain_controllers(), Processor("EQ", PALETTE[4], eq)])


def mini_section(count: int, name: str = "Mini") -> Processor:
    """A section of ``count`` Mini pages (a Lua source's Mini preset): 8 pots (pot 8 of every
    third page a gap) and 4 context buttons (toggles, the first a trigger)."""
    pages = []
    for p in range(count):
        pots = [Control(f"P{p + 1} Pot {k + 1}", 0.5, fmt=percent) if k < 7 or p % 3 else None for k in range(MINI_COLUMNS)]
        buttons = [Control(f"P{p + 1} Btn {k + 1}", 0, 0, 1, trigger=k == 0, toggle=k > 0) for k in range(MINI_BUTTONS)]
        pages.append(ControlPage(f"{name} {p + 1}", pots, buttons))
    return Processor(name, PALETTE[5], pages, mini=True)


@dataclass
class Screen:
    """The host screen's selection: a page (global index in the chain's pages) and a controller
    of it (0..3)."""

    page: int = 0
    slot: int = 0


class HostPages:
    """The simulated host's pages: one chain per track of the DAW (the selected track is shown)
    and the screen's selection."""

    def __init__(self, daw, chains: list[Chain] | None = None, mini_pages: int = 0, screen_paging: int = 0):
        self.daw = daw
        self.screen_paging = screen_paging
        """0, or the controllers paged at once (4, 8): the Grid layout's sections as screen pages
        (4 × 4, a zynthian page a row), a control set ``screen_paging // 4`` rows."""
        if chains is None:
            chains = []
            for track in daw.tracks:
                if "drum" in track.name.lower():
                    chains.append(drum_chain(track.name))
                elif track.type == "AUDIO":
                    chains.append(audio_chain(track.name))
                else:
                    chains.append(synth_chain(track.name, "Helm" if len(chains) % 2 == 0 else "ZynAddSubFX"))
                    if mini_pages:
                        # Opt-in: a Lua source's Mini preset after the synth
                        chains[-1].sections.insert(2, mini_section(mini_pages))
        self.chains = chains
        self.screens = [Screen() for _ in chains]
        self.generation = 0
        """Counts the changes of the screen and the chains' structure (the views report them)."""

    @property
    def chain_index(self) -> int:
        tracks = self.daw.tracks
        selected = next((i for i, t in enumerate(tracks) if t.selected), 0)
        return min(selected, len(self.chains) - 1)

    @property
    def chain(self) -> Chain:
        return self.chains[self.chain_index]

    @property
    def screen(self) -> Screen:
        return self.screens[self.chain_index]

    def pages(self) -> list[tuple[int, ControlPage]]:
        """The chain's pages in order: (section index, page)."""
        return [(s, page) for s, section in enumerate(self.chain.sections) for page in section.pages]

    def select_on_screen(self, page: int, slot: int = 0) -> None:
        """Select a page and its controller on the screen (zynthian's touch or encoders)."""
        all_pages = self.pages()
        page = max(0, min(len(all_pages) - 1, page))
        slots = len(all_pages[page][1].controls) if all_pages else CELLS_PER_SET
        screen = self.screen
        if (screen.page, screen.slot) != (page, slot):
            screen.page, screen.slot = page, max(0, min(slots - 1, slot))
            self.generation += 1

    def step_on_screen(self, delta: int) -> None:
        """The previous / next page on the screen (zynthian's ARROW_UP / ARROW_DOWN)."""
        self.select_on_screen(self.screen.page + delta)


@dataclass
class GridRow:
    """A row of the Grid layout: a section's controllers (up to 6), each with its zynthian page
    (global index) and its slot there; a Mini row: its page's 8 pots in place (a gap: None) and
    its context buttons."""

    section: int
    name: str
    cells: list[tuple[int, int, Control | None]]
    buttons: list[tuple[int, int, Control | None]] = field(default_factory=list)


@dataclass
class GridPage:
    """A page of the Grid layout: up to 6 rows of one section (Mini: rows of 8, up to the
    show's rows)."""

    name: str
    rows: list[GridRow]
    columns: int = GRID_COLUMNS
    rows_per_set: int = 1
    """The rows of a control set (a screen page's paging window), else 1."""

    @property
    def row_count(self) -> int:
        """The rows reported (``HostPageRows``): 6 for rows of 6, a Mini or screen page's own rows."""
        return len(self.rows) if self.columns in (MINI_COLUMNS, SCREEN_COLUMNS) else WINDOW_ROWS

    @property
    def set_count(self) -> int:
        return -(-len(self.rows) // self.rows_per_set)

    def set_of(self, row: int) -> int:
        return row // self.rows_per_set


class HostPageView:
    """The pages of one bridge: the layout for its surface, the reports and the commands."""

    def __init__(self, pages: HostPages):
        self.pages = pages
        self.shown = False
        self.columns = 8
        self.rows = WINDOW_ROWS
        """The rows of the show (the Grid layout caps the Mini rows of a host page at them)."""
        self.layout = protocol.HostPageLayout.DEFAULT
        self._reported_cells = 0
        """The most cells reported (cells beyond the current page are reported empty)."""
        self.epoch = 0
        self._structure = None
        self._generation = None
        self.dropped = 0
        """Cell commands of another epoch (tests)."""
        self._held: dict[int, Control] = {}
        """The triggers held, by cell: a release reaches the one its press did, of any epoch."""

    # Layout

    @property
    def grid(self) -> bool:
        return self.layout == protocol.HostPageLayout.GRID

    def grid_pages(self) -> list[GridPage]:
        """The Grid layout of the chain: per section its controllers (gaps skipped) packed into
        rows of 6, the rows in pages of up to 6."""
        result = []
        index = 0
        for s, section in enumerate(self.pages.chain.sections):
            if section.mini:
                rows = []
                for page in section.pages:
                    rows.append(GridRow(s, page.title, [(index, slot, control) for slot, control in enumerate(page.controls[:MINI_COLUMNS])],
                                        [(index, k, button) for k, button in enumerate(page.buttons[:MINI_BUTTONS])]))
                    index += 1
                size = max(1, min(WINDOW_ROWS, self.rows))
                windows = [rows[i:i + size] for i in range(0, len(rows), size)]
                for w, window in enumerate(windows):
                    result.append(GridPage(f"{section.name} {w + 1}" if len(windows) > 1 else section.name, window, MINI_COLUMNS))
                continue
            if self.pages.screen_paging:
                # A zynthian page a row, in place; the set: the paging window (the Chain one row)
                rows = []
                for page in section.pages:
                    rows.append(GridRow(s, page.title, [(index, slot, control) for slot, control in enumerate(page.controls[:SCREEN_COLUMNS])]))
                    index += 1
                per_set = 1 if s == 0 else max(1, self.pages.screen_paging // CELLS_PER_SET)
                for first in range(0, len(rows), SCREEN_ROWS):
                    name = f"{section.name} {first + 1}-{min(first + SCREEN_ROWS, len(rows))}" if len(rows) > SCREEN_ROWS else section.name
                    result.append(GridPage(name, rows[first:first + SCREEN_ROWS], SCREEN_COLUMNS, per_set))
                continue
            controls = []
            for page in section.pages:
                for slot, control in enumerate(page.controls):
                    if control is not None:
                        controls.append((index, slot, control))
                index += 1
            rows = [controls[i:i + GRID_COLUMNS] for i in range(0, len(controls), GRID_COLUMNS)]
            named = [GridRow(s, f"{section.name} {r + 1}" if len(rows) > 1 else section.name, cells) for r, cells in enumerate(rows)]
            windows = [named[i:i + WINDOW_ROWS] for i in range(0, len(named), WINDOW_ROWS)]
            for w, window in enumerate(windows):
                result.append(GridPage(f"{section.name} {w + 1}" if len(windows) > 1 else section.name, window))
        return result

    def grid_position(self) -> tuple[int, int]:
        """The page and the row of the screen's controller (else of its page) in the Grid layout."""
        screen = self.pages.screen
        fallback = None
        for p, page in enumerate(self.grid_pages()):
            for r, row in enumerate(page.rows):
                for global_index, slot, _ in row.cells:
                    if (global_index, slot) == (screen.page, screen.slot):
                        return p, r
                    if global_index == screen.page and fallback is None:
                        fallback = (p, r)
        return fallback or (0, 0)

    def grid_page(self) -> GridPage | None:
        pages = self.grid_pages()
        page = self.grid_position()[0]
        return pages[page] if page < len(pages) else None

    def grid_row(self, row: int) -> GridRow | None:
        page = self.grid_page()
        rows = page.rows if page is not None else []
        return rows[row] if 0 <= row < len(rows) else None

    def grid_place(self, cell: int) -> tuple[GridRow | None, int, bool]:
        """The row of a cell of the Grid layout, its column (or context button) and whether it is
        a context button (a cell after the grid block)."""
        page = self.grid_page()
        columns = page.columns if page is not None else GRID_COLUMNS
        block = columns * (page.row_count if page is not None else WINDOW_ROWS)
        if cell >= block:
            row, k = divmod(cell - block, MINI_BUTTONS)
            return self.grid_row(row), k, True
        row, column = divmod(cell, columns)
        return self.grid_row(row), column, False

    def select_grid_row(self, row: GridRow | None) -> None:
        """Select a row: its first controller on the screen."""
        if row is not None and row.cells:
            self.pages.select_on_screen(row.cells[0][0], row.cells[0][1])

    @property
    def sets_per_row(self) -> int:
        return self.columns // CELLS_PER_SET

    @property
    def sets_per_window(self) -> int:
        return self.sets_per_row * WINDOW_ROWS

    @property
    def window(self) -> int:
        if self.grid:
            return self.grid_position()[0]
        return self.pages.screen.page // self.sets_per_window

    def window_count(self) -> int:
        if self.grid:
            return max(1, len(self.grid_pages()))
        return max(1, math.ceil(len(self.pages.pages()) / self.sets_per_window))

    def shown_sets(self) -> list[tuple[int, int, ControlPage]]:
        """The pages of the window: (global index, section index, page)."""
        first = self.window * self.sets_per_window
        all_pages = self.pages.pages()
        return [(first + i, s, page) for i, (s, page) in enumerate(all_pages[first:first + self.sets_per_window])]

    def cell_of(self, cell: int) -> tuple[int, Control | None] | None:
        """The global page index and the controller of a cell, None if no page is there."""
        row, column = divmod(cell, self.columns)
        if self.grid:
            place, column, button = self.grid_place(cell)
            if place is None:
                return None
            cells = place.buttons if button else place.cells
            if column >= len(cells):
                return place.cells[0][0], None
            return cells[column][0], cells[column][2]
        index = row * self.sets_per_row + column // CELLS_PER_SET
        sets = self.shown_sets()
        if not 0 <= row < WINDOW_ROWS or index >= len(sets):
            return None
        global_index, _, page = sets[index]
        slot = column % CELLS_PER_SET
        return global_index, (page.controls[slot] if slot < len(page.controls) else None)

    def _check_structure(self) -> None:
        """A new epoch when the cells hold other controllers (chain, window, layout)."""
        # The show's rows matter only for the Mini rows a page
        rows = self.rows if any(section.mini for section in self.pages.chain.sections) else None
        structure = (self.pages.chain_index, self.window, self.columns, self.layout, rows)
        if structure != self._structure:
            self._structure = structure
            self.epoch = (self.epoch + 1) & 0xFFFF

    # Reports

    def report(self, put) -> None:
        """Report the page (change-only through ``put``); nothing while not shown."""
        if not self.shown:
            return
        self._check_structure()
        if self.grid:
            self.report_grid(put)
            return
        pages = self.pages
        chain = pages.chain
        screen = pages.screen
        sets = self.shown_sets()
        put(M.HOST_PAGE_EPOCH, self.epoch)
        put(M.HOST_PAGE_EXISTS, True)
        put(M.HOST_PAGE_TITLE, f"Host · {chain.name}")
        put(M.HOST_PAGE_COLUMNS, self.columns)
        put(M.HOST_PAGE_ROWS, WINDOW_ROWS)
        all_pages = pages.pages()
        windows = self.window_count()
        put(M.HOST_PAGE_COUNT, windows)
        for w in range(windows):
            first = all_pages[w * self.sets_per_window]
            put(M.HOST_PAGE_NAME | w << 16, f"{chain.sections[first[0]].name} {first[1].title}")
        put(M.HOST_PAGE_SELECTED, self.window)
        put(M.HOST_SECTION_COUNT, len(chain.sections))
        for s, section in enumerate(chain.sections):
            put(M.HOST_SECTION_NAME | s << 16, section.name)
            put(M.HOST_SECTION_COLOR | s << 16, section.color)
        put(M.HOST_SET_COUNT, len(sets))
        selected_set = -1
        for i, (global_index, s, page) in enumerate(sets):
            put(M.HOST_SET_NAME | i << 16, page.title)
            put(M.HOST_SET_SECTION | i << 16, s)
            put(M.HOST_SET_COLOR | i << 16, chain.sections[s].color)
            if global_index == screen.page:
                selected_set = i
        put(M.HOST_SET_SELECTED, selected_set)
        put(M.HOST_SECTION_SELECTED, all_pages[screen.page][0] if all_pages else -1)
        selected_cell = -1
        for cell in range(self.columns * WINDOW_ROWS):
            base = cell << 16
            place = self.cell_of(cell)
            control = place[1] if place else None
            index = cell // self.columns * self.sets_per_row + cell % self.columns // CELLS_PER_SET
            if control is None:
                put(M.HOST_CELL_KIND | base, KIND_EMPTY)
                put(M.HOST_CELL_NAME | base, "")
                put(M.HOST_CELL_ENABLED | base, False)
                put(M.HOST_CELL_SET | base, index if place else -1)
                continue
            section = chain.sections[sets[index][1]]
            put(M.HOST_CELL_KIND | base, control.kind)
            put(M.HOST_CELL_NAME | base, control.name)
            put(M.HOST_CELL_COLOR | base, section.color)
            put(M.HOST_CELL_VALUE | base, control.fraction)
            put(M.HOST_CELL_TEXT | base, control.text)
            put(M.HOST_CELL_STEPS | base, control.steps)
            put(M.HOST_CELL_ON | base, control.on)
            put(M.HOST_CELL_ENABLED | base, True)
            put(M.HOST_CELL_SET | base, index)
            if place[0] == screen.page and cell % CELLS_PER_SET == screen.slot:
                selected_cell = cell
        put(M.HOST_PAGE_ROW, (selected_set // self.sets_per_row) if selected_set >= 0 else 0)
        put(M.HOST_CELL_SELECTED, selected_cell)

    def report_grid(self, put) -> None:
        """The Grid layout: rows of 6 cells, one control set per row."""
        chain = self.pages.chain
        screen = self.pages.screen
        pages = self.grid_pages()
        page_index, row_index = self.grid_position()
        rows = pages[page_index].rows if pages else []
        columns = pages[page_index].columns if pages else GRID_COLUMNS
        row_count = pages[page_index].row_count if pages else WINDOW_ROWS
        put(M.HOST_PAGE_EPOCH, self.epoch)
        put(M.HOST_PAGE_EXISTS, True)
        put(M.HOST_PAGE_TITLE, f"Host · {chain.name}")
        put(M.HOST_PAGE_COLUMNS, columns)
        put(M.HOST_PAGE_ROWS, row_count)
        put(M.HOST_PAGE_COUNT, len(pages))
        for p, page in enumerate(pages):
            put(M.HOST_PAGE_NAME | p << 16, page.name)
        put(M.HOST_PAGE_SELECTED, page_index)
        put(M.HOST_SECTION_COUNT, len(chain.sections))
        for s, section in enumerate(chain.sections):
            put(M.HOST_SECTION_NAME | s << 16, section.name)
            put(M.HOST_SECTION_COLOR | s << 16, section.color)
        page = pages[page_index] if pages else GridPage("", [])
        put(M.HOST_SET_COUNT, page.set_count)
        for i in range(page.set_count):
            members = rows[i * page.rows_per_set:(i + 1) * page.rows_per_set]
            put(M.HOST_SET_NAME | i << 16, " / ".join(row.name for row in members))
            put(M.HOST_SET_SECTION | i << 16, members[0].section)
            put(M.HOST_SET_COLOR | i << 16, chain.sections[members[0].section].color)
        put(M.HOST_SET_SELECTED, page.set_of(row_index) if rows else -1)
        put(M.HOST_SECTION_SELECTED, rows[row_index].section if rows else -1)
        selected_cell = -1
        block = columns * row_count
        places = [(cell, *divmod(cell, columns), False) for cell in range(block)]
        places += [(block + r * MINI_BUTTONS + k, r, k, True) for r, row in enumerate(rows) for k in range(len(row.buttons))]
        count = places[-1][0] + 1 if places else 0
        places += [(cell, -1, 0, False) for cell in range(count, self._reported_cells)]
        self._reported_cells = max(self._reported_cells, count)
        for cell, r, column, button in places:
            base = cell << 16
            row = rows[r] if 0 <= r < len(rows) else None
            cells = (row.buttons if button else row.cells) if row is not None else []
            control = cells[column][2] if column < len(cells) else None
            if control is None:
                put(M.HOST_CELL_KIND | base, KIND_EMPTY)
                put(M.HOST_CELL_NAME | base, "")
                put(M.HOST_CELL_ENABLED | base, False)
                put(M.HOST_CELL_SET | base, page.set_of(r) if row is not None else -1)
                continue
            global_index, slot, _ = cells[column]
            put(M.HOST_CELL_KIND | base, control.kind)
            put(M.HOST_CELL_NAME | base, control.name)
            put(M.HOST_CELL_COLOR | base, chain.sections[row.section].color)
            put(M.HOST_CELL_VALUE | base, control.fraction)
            put(M.HOST_CELL_TEXT | base, control.text)
            put(M.HOST_CELL_STEPS | base, control.steps)
            put(M.HOST_CELL_ON | base, control.on)
            put(M.HOST_CELL_ENABLED | base, True)
            put(M.HOST_CELL_SET | base, page.set_of(r))
            if not button and (global_index, slot) == (screen.page, screen.slot):
                selected_cell = cell
        put(M.HOST_PAGE_ROW, row_index)
        put(M.HOST_CELL_SELECTED, selected_cell)

    # Commands

    def show(self, columns: int, layout: int, on: bool, forget: Callable[[], None], rows: int = WINDOW_ROWS) -> None:
        """``hostpage show``: the layout for the surface (Grid: rows of 6, Mini rows of 8 up to
        ``rows`` a page; else 8 columns: two pages a row), a dump."""
        self.shown = bool(on)
        if on:
            self.rows = rows
            self.layout = protocol.HostPageLayout(layout)
            self.columns = GRID_COLUMNS if self.grid else 8 if columns >= 8 else CELLS_PER_SET
            forget()

    def _control(self, cell: int, epoch: int):
        if epoch != self.epoch:
            self.dropped += 1
            return None
        return self.cell_of(cell)

    def turn(self, cell: int, epoch: int, unit: int, fine: bool, delta: int) -> bool:
        place = self._control(cell, epoch)
        if place is not None and place[1] is not None:
            if unit == protocol.TurnUnit.DETENT:
                place[1].nudge(delta, fine)
            else:
                place[1].turn_travel(delta, fine)
        return True

    def press(self, cell: int, epoch: int, pressed: bool) -> bool:
        if not pressed:
            held = self._held.pop(cell, None)
            if held is not None:
                held.held = False
            return True
        place = self._control(cell, epoch)
        if place is None:
            return True
        global_index, control = place
        # A tap selects the page and the controller on the screen, then acts by its kind
        if self.grid:
            row, column, button = self.grid_place(cell)
            # A context button acts without selecting a pot
            if row is not None and not button and column < len(row.cells) and row.cells[column][2] is not None:
                self.pages.select_on_screen(row.cells[column][0], row.cells[column][1])
        else:
            self.pages.select_on_screen(global_index, cell % self.columns % CELLS_PER_SET)
        if control is not None:
            control.press()
            if control.trigger:
                control.held = True
                self._held[cell] = control
        return True

    def reset(self, cell: int, epoch: int) -> bool:
        place = self._control(cell, epoch)
        if place is not None and place[1] is not None:
            place[1].reset()
        return True

    def select_row(self, row: int) -> bool:
        """The page in the row (with two a row: the same half as before; Grid: the row)."""
        if self.grid:
            self.select_grid_row(self.grid_row(row))
            return True
        half = self.pages.screen.page % self.sets_per_row
        index = self.window * self.sets_per_window + row * self.sets_per_row + half
        count = len(self.pages.pages())
        if 0 <= row < WINDOW_ROWS and count:
            self.pages.select_on_screen(min(index, count - 1))
        return True

    def select_window(self, window: int, last: bool = False) -> bool:
        """Show the window: select its first page, or its last one (``<`` from a window's first
        set, ``HostPagePage`` with ``PageEnd.LAST``)."""
        if self.grid:
            pages = self.grid_pages()
            if 0 <= window < len(pages) and pages[window].rows:
                self.select_grid_row(pages[window].rows[-1 if last else 0])
            return True
        if 0 <= window < self.window_count():
            first = window * self.sets_per_window
            if last:
                count = len(self.pages.pages())
                first = min(first + self.sets_per_window, count) - 1
            self.pages.select_on_screen(first)
        return True

    def select_set(self, index: int) -> bool:
        if self.grid:
            # The set's first row (a set of a screen page: the paging window's rows)
            page = self.grid_page()
            self.select_grid_row(self.grid_row(index * (page.rows_per_set if page is not None else 1)))
            return True
        sets = self.shown_sets()
        if 0 <= index < len(sets):
            self.pages.select_on_screen(sets[index][0])
        return True

    def select_section(self, section: int) -> bool:
        first = next((i for i, (s, _) in enumerate(self.pages.pages()) if s == section), None)
        if first is not None:
            self.pages.select_on_screen(first)
        return True


HOST_PAGE_COMMANDS = (Cmd.HOST_PAGE_SHOW, Cmd.HOST_PAGE_CELL_TURN, Cmd.HOST_PAGE_CELL_PRESS, Cmd.HOST_PAGE_CELL_TOUCH,
                      Cmd.HOST_PAGE_CELL_RESET, Cmd.HOST_PAGE_ROW, Cmd.HOST_PAGE_PAGE, Cmd.HOST_PAGE_SET, Cmd.HOST_PAGE_SECTION)
