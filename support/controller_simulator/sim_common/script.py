# Copyright (c) 2026 Hannes Janetzek
# Licensed under LGPLv3 - http://www.gnu.org/licenses/lgpl-3.0.txt

"""The scripted actions of automated runs (``--tap``, ``--latch``, ``--strip``, ``--action-delay``,
``--action-gap``; README "Automated runs"), without Qt. Each action becomes a request of the
control protocol (sim_common.control), so the command line and the control socket share one
implementation.

Targets: a button by its name (sim_common.state.control_names, e.g. "Song", "Scene 1") or its
label; ``pad:R,C`` (1-based, row 1 = the top row as drawn, column 1 = the left column). A strip is
``N`` (1-based). A duration ``@600ms`` / ``@1.5s`` holds a tap (or a strip touch) that long.

The actions run in the order given on the command line: the first after the delay, each next one
the gap after the previous one has ended (after its hold)."""

import argparse
import re
from dataclasses import dataclass

DEFAULT_GAP = 0.2
_DURATION = re.compile(r"^(\d+(?:\.\d*)?|\.\d+)(ms|s)$")
_STRIP = re.compile(r"^(\d+):(\d+)$")


class ScriptError(ValueError):
    pass


@dataclass(frozen=True)
class Action:
    kind: str  # "tap", "latch", "strip"
    target: str
    """The button name or label, "pad:R,C", or the strip number."""
    hold: float = 0.0
    """Seconds between the press (the strip's move) and the release."""
    value: int = 0
    """The strip's value (0..127)."""

    def request(self) -> dict:
        """The request of the control protocol."""
        hold = round(self.hold * 1000)
        if self.kind == "strip":
            return {"cmd": "strip", "n": int(self.target), "value": self.value, "hold": hold}
        if self.kind == "latch":
            return {"cmd": "press", "target": self.target}
        return {"cmd": "tap", "target": self.target, "hold": hold}


def parse_duration(text: str) -> float:
    m = _DURATION.match(text.strip())
    if not m:
        raise ScriptError(f"bad duration {text!r} (e.g. 600ms or 1.5s)")
    return float(m.group(1)) / (1000.0 if m.group(2) == "ms" else 1.0)


def parse_action(kind: str, text: str) -> Action:
    """``--tap TARGET[@DURATION]``, ``--latch TARGET``, ``--strip N:VALUE[@DURATION]``."""
    target, hold = text, 0.0
    if "@" in text:
        target, _, duration = text.rpartition("@")
        if kind == "latch":
            raise ScriptError(f"--latch {text!r}: a latched button stays pressed, it takes no duration")
        hold = parse_duration(duration)
    if not target:
        raise ScriptError(f"--{kind} {text!r}: no target")
    if kind == "strip":
        m = _STRIP.match(target)
        if not m or not 0 <= int(m.group(2)) <= 127:
            raise ScriptError(f"--strip {text!r}: expected N:VALUE[@DURATION] with VALUE 0..127, e.g. 1:100 or 1:100@500ms")
        return Action("strip", m.group(1), hold, int(m.group(2)))
    return Action(kind, target, hold)


class _Append(argparse.Action):
    """Collects --tap / --latch / --strip in one list, in the order given."""

    def __call__(self, parser, namespace, values, option_string=None):
        try:
            action = parse_action(self.const, values)
        except ScriptError as ex:
            raise argparse.ArgumentError(self, str(ex)) from None
        actions = list(getattr(namespace, "actions", None) or [])
        actions.append(action)
        setattr(namespace, "actions", actions)


def add_action_args(parser: argparse.ArgumentParser, strips: bool = True) -> None:
    parser.set_defaults(actions=[])
    parser.add_argument("--tap", action=_Append, const="tap", metavar="TARGET[@DURATION]",
                        help="for automated runs: press and release a button (its name or label) or a pad (pad:R,C, "
                             "1-based, row 1 at the top); @600ms / @1.5s holds it that long (repeatable)")
    parser.add_argument("--latch", action=_Append, const="latch", metavar="TARGET",
                        help="for automated runs: press a button or pad (as --tap) and keep it pressed")
    if strips:
        parser.add_argument("--strip", action=_Append, const="strip", metavar="N:VALUE[@DURATION]",
                            help="for automated runs: touch strip N (1-based), move it to VALUE (0..127), release it "
                                 "(after DURATION)")
    parser.add_argument("--action-delay", type=float, default=1.5,
                        help="seconds before the first --tap / --latch / --strip (default 1.5)")
    parser.add_argument("--action-gap", type=float, default=DEFAULT_GAP,
                        help=f"seconds between the actions, after a hold (default {DEFAULT_GAP})")
