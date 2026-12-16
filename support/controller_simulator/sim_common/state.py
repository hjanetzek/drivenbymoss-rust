# Copyright (c) 2026 Hannes Janetzek
# Licensed under LGPLv3 - http://www.gnu.org/licenses/lgpl-3.0.txt

"""The text state dump of the simulators (``--dump PATH``, README "State dump"), without Qt: the
pads as rows and columns, the buttons by a unique name, the common header and the atomic write.

The pad grid: row 1 is the top row as drawn, column 1 the left column (``pad_grid``), the same
convention as the ``pad:R,C`` targets of ``--tap`` / ``--latch`` (sim_common.script)."""

import datetime
import json
import os

DUMP_FORMAT = "dbm-sim-state"
DUMP_VERSION = 1


def hex_rgb(rgb) -> str:
    return "#%02x%02x%02x" % tuple(max(0, min(255, int(v))) for v in rgb)


def pad_grid(controls) -> list[list]:
    """The pads (controls of kind "pad") as rows (top first) of columns (left first), by their
    drawn position. A grid without a pad at a place has None there."""
    pads = [c for c in controls if c.kind == "pad"]
    if not pads:
        return []
    ys = sorted({round(c.y, 1) for c in pads})
    xs = sorted({round(c.x, 1) for c in pads})
    rows: list[list] = [[None] * len(xs) for _ in ys]
    for c in pads:
        rows[ys.index(round(c.y, 1))][xs.index(round(c.x, 1))] = c
    return rows


def control_names(controls, kind: str = "button") -> dict[str, object]:
    """The controls of a kind by a unique name: the help label if the control has one (e.g.
    "Scene 1", "Page ◂", "Knob 1"), else its label, else its template id, else "#<key>"; names
    which occur twice get the template id (or "#<key>") appended in brackets, e.g.
    "◀ (EncoderLeft)"."""
    chosen = [c for c in controls if c.kind == kind]
    plain = [getattr(c, "help_label", "") or c.label or getattr(c, "template", "") or f"#{c.key}" for c in chosen]
    names: dict[str, object] = {}
    for name, c in zip(plain, chosen):
        if plain.count(name) > 1:
            name = f"{name} ({getattr(c, 'template', '') or '#' + str(c.key)})"
        names[name] = c
    return names


def button_names(controls) -> dict[str, object]:
    return control_names(controls, "button")


def find_control(controls, kind: str, name: str):
    """A control by its unique name, else the first with this label, help label or template id."""
    found = control_names(controls, kind).get(name)
    if found is not None:
        return found
    return next((c for c in controls if c.kind == kind
                 and name in (c.label, getattr(c, "help_label", ""), getattr(c, "template", "") or None)), None)


# The parts of a dump which are not compared by dump_since
_META = ("format", "version", "model", "time", "id")


def entities(state: dict) -> dict[str, object]:
    """A dump as flat entities for dump_since: "pad:R,C", "button:NAME", "strip:N", "meter:N",
    "display:N", "encoder:NAME", ... (a list section by its 1-based index, a map section by its
    keys, the singular of the section's name as prefix), other values by their key."""
    flat: dict[str, object] = {}
    for section, value in state.items():
        if section in _META:
            continue
        prefix = section[:-1] if section.endswith("s") else section
        if section == "pads":
            for r, row in enumerate(value):
                for c, cell in enumerate(row):
                    flat[f"pad:{r + 1},{c + 1}"] = cell
        elif isinstance(value, dict) and section != "touchstrip":
            for key, item in value.items():
                flat[f"{prefix}:{key}"] = item
        elif isinstance(value, list):
            for i, item in enumerate(value):
                flat[f"{prefix}:{i + 1}"] = item
        else:
            flat[section] = value
    return flat


def changes(old: dict[str, object], new: dict[str, object]) -> dict[str, object]:
    """The entities which differ (new or changed) with their new value."""
    return {key: value for key, value in new.items() if old.get(key, None) != value or key not in old}


def header(model: str) -> dict:
    return {"format": DUMP_FORMAT, "version": DUMP_VERSION, "model": model,
            "time": datetime.datetime.now().astimezone().isoformat(timespec="milliseconds")}


def write_dump(path: str, state: dict) -> None:
    """Write the state as JSON, replacing the file at once (a reader never sees half a file)."""
    tmp = f"{path}.tmp{os.getpid()}"
    with open(tmp, "w", encoding="utf-8") as f:
        f.write(format_dump(state))
    os.replace(tmp, path)


def format_dump(state: dict) -> str:
    """JSON with a line per section item (a pad row, a button, a strip), for reading and diffs."""
    def compact(value) -> str:
        return json.dumps(value, ensure_ascii=False)

    def section(value) -> str:
        if isinstance(value, dict) and value and all(isinstance(v, (dict, list)) for v in value.values()):
            return "{\n" + ",\n".join(f"  {compact(k)}: {compact(v)}" for k, v in value.items()) + "\n }"
        if isinstance(value, list) and value and all(isinstance(v, (dict, list)) for v in value):
            return "[\n" + ",\n".join(f"  {compact(v)}" for v in value) + "\n ]"
        return compact(value)

    return "{\n" + ",\n".join(f" {compact(k)}: {section(v)}" for k, v in state.items()) + "\n}\n"
