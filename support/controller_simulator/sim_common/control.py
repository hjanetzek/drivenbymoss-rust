# Copyright (c) 2026 Hannes Janetzek
# Licensed under LGPLv3 - http://www.gnu.org/licenses/lgpl-3.0.txt

"""Remote control of a simulator, without Qt (README "Control socket"): the commands
(``Controller``), the Unix socket with JSON lines (``ControlServer``) and what a run does besides
the GUI (``Session``: the scripted actions, ``--dump`` at quit and on SIGUSR1, ``--control``).

A request is one JSON object per line, ``{"cmd": "tap", "target": "pad:3,2", "hold": 600}``
(an optional ``"id"`` is echoed); the response is one JSON line, ``{"ok": true, "cmd": "tap",
...}`` or ``{"ok": false, "cmd": "tap", "error": "..."}``. A connection's requests are handled one
after another; a command answers when it is done (a tap after its release).

The device model (MaschineDevice, midi_simulator's GridDevice) has ``controls`` (kind, label,
help_label, template, key, index), ``press_button``/``release_button``, ``press_pad``/
``release_pad``, ``turn_encoder``, maybe ``touch_encoder``, ``move_strip``/``touch_strip``,
``push_of(encoder)``, ``dump_state()``, ``last_receive`` (the clock of the last MIDI from the host),
``clock``, ``present``."""

import json
import os
import re
import signal
import socket
import threading
from typing import Callable

from . import state as sim_state
from .script import ScriptError

PAD_VELOCITY = 100
DEFAULT_WAIT_TIMEOUT_MS = 10000
SNAPSHOTS = 32
_PAD = re.compile(r"^pad:(\d+),(\d+)$")

Reply = Callable[[dict], None]

COMMANDS = {
    "press": "press TARGET: press a button (name or label) or a pad (pad:R,C) and keep it pressed",
    "release": "release TARGET",
    "tap": "tap TARGET [hold=MS]: press, (hold,) release; answers after the release",
    "strip": "strip N VALUE [hold=MS]: touch strip N, move it to VALUE (0..127), (hold,) release",
    "strip_touch": "strip_touch N on|off",
    "strip_move": "strip_move N VALUE: move (touching it first), no release",
    "encoder": "encoder NAME DELTA: turn by DELTA steps (relative, negative: left)",
    "encoder_touch": "encoder_touch NAME on|off (models with touch-sensitive encoders)",
    "encoder_push": "encoder_push NAME [hold=MS]: tap the encoder's push",
    "screenshot": "screenshot PATH: grab the window to a PNG (not with --no-gui)",
    "dump": "dump: the state (the --dump JSON) with its id",
    "dump_since": "dump_since [ID]: the entities which changed since the last dump (or dump ID)",
    "wait_idle": "wait_idle MS [timeout=MS] [mode=state|midi]: answer once the state (or: the MIDI from the host) "
                 "didn't change for MS (default timeout 10000)",
    "targets": "targets: the valid pads, buttons, encoders and strips",
    "help": "help: the commands",
    "quit": "quit [gone=true|false]: quit the simulator, with or without the device's gone message",
}


def _truth(value) -> bool:
    if isinstance(value, str):
        if value.lower() in ("1", "true", "on", "yes", "down"):
            return True
        if value.lower() in ("0", "false", "off", "no", "up"):
            return False
        raise ScriptError(f"expected on/off, got {value!r}")
    return bool(value)


def _int(request: dict, key: str, default=None) -> int:
    value = request.get(key, default)
    if value is None:
        raise ScriptError(f"missing {key!r}")
    try:
        return int(value)
    except (TypeError, ValueError):
        raise ScriptError(f"{key!r} must be an integer, got {value!r}") from None


class Controller:
    """The commands on a device. Runs on the loop's thread (``loop``: sim_common.loop)."""

    def __init__(self, device, loop, log: Callable[[str], None] | None = None,
                 screenshot: Callable[[str], None] | None = None, quit: Callable[[bool], None] | None = None):
        self.device = device
        self.loop = loop
        self.log = log
        self.screenshot = screenshot
        self.quit_hook = quit
        self._dump_id = 0
        self._snapshots: dict[int, dict] = {}

    # Targets

    def valid_targets(self) -> dict:
        grid = sim_state.pad_grid(self.device.controls)
        result = {"pads": f"pad:R,C with R 1..{len(grid)}, C 1..{len(grid[0])} (row 1 at the top)" if grid else "",
                  "buttons": list(sim_state.control_names(self.device.controls, "button")),
                  "encoders": list(sim_state.control_names(self.device.controls, "encoder")),
                  "strips": len([c for c in self.device.controls if c.kind == "strip"])}
        return result

    def _valid_text(self) -> str:
        valid = self.valid_targets()
        parts = [valid["pads"]] if valid["pads"] else []
        parts.append("buttons: " + ", ".join(repr(n) for n in valid["buttons"]))
        return "; ".join(parts)

    def target(self, name) -> tuple[Callable[[], None], Callable[[], None]]:
        """(press, release) of a button or a pad."""
        if not isinstance(name, str) or not name:
            raise ScriptError(f"missing target; valid: {self._valid_text()}")
        m = _PAD.match(name)
        if m:
            grid = sim_state.pad_grid(self.device.controls)
            row, column = int(m.group(1)), int(m.group(2))
            pad = grid[row - 1][column - 1] if grid and 1 <= row <= len(grid) and 1 <= column <= len(grid[0]) else None
            if pad is None:
                raise ScriptError(f"no pad {name!r}; valid: {self._valid_text()}")
            return (lambda: self.device.press_pad(pad.key, PAD_VELOCITY)), (lambda: self.device.release_pad(pad.key))
        control = sim_state.find_control(self.device.controls, "button", name)
        if control is None:
            raise ScriptError(f"no button {name!r}; valid: {self._valid_text()}")
        return (lambda: self.device.press_button(control.key)), (lambda: self.device.release_button(control.key))

    def encoder(self, name):
        control = sim_state.find_control(self.device.controls, "encoder", str(name))
        if control is None:
            names = ", ".join(repr(n) for n in sim_state.control_names(self.device.controls, "encoder"))
            raise ScriptError(f"no encoder {name!r}; valid: {names or 'none on this model'}")
        return control

    def strip(self, request: dict) -> int:
        n = _int(request, "n")
        strips = sorted(c.index for c in self.device.controls if c.kind == "strip")
        if n - 1 not in strips or not hasattr(self.device, "move_strip"):
            raise ScriptError(f"no strip {n}; valid: {'1..' + str(len(strips)) if strips else 'none on this model'}")
        return n - 1

    # Commands

    def check(self, request: dict) -> None:
        """Raise ScriptError if the request can't run (an unknown command or target)."""
        self._prepare(request)

    def handle(self, request: dict, reply: Reply) -> None:
        """Run a request, ``reply`` gets the response (maybe later, e.g. after a hold)."""
        cmd = request.get("cmd") if isinstance(request, dict) else None
        base = {"cmd": cmd}
        if isinstance(request, dict) and "id" in request:
            base["id"] = request["id"]

        def answer(data: dict | None = None, error: str | None = None) -> None:
            response = dict(base)
            response["ok"] = error is None
            if error is not None:
                response["error"] = error
            response.update(data or {})
            reply(response)

        try:
            run = self._prepare(request)
        except ScriptError as ex:
            answer(error=str(ex))
            return
        if self.log:
            self.log("control: " + json.dumps(request, ensure_ascii=False))
        try:
            run(answer)
        except ScriptError as ex:
            answer(error=str(ex))

    def _hold(self, request: dict) -> float:
        hold = _int(request, "hold", 0)
        if hold < 0:
            raise ScriptError("'hold' must be >= 0 (ms)")
        return hold / 1000.0

    def _later(self, seconds: float, fn: Callable[[], None]) -> None:
        if seconds > 0:
            self.loop.call_later(seconds, fn)
        else:
            fn()

    def _prepare(self, request) -> Callable[[Callable], None]:
        if not isinstance(request, dict):
            raise ScriptError("a request is a JSON object with \"cmd\"")
        cmd = request.get("cmd")
        d = self.device
        if cmd in ("press", "release", "tap"):
            press, release = self.target(request.get("target"))
            if cmd == "press":
                return lambda answer: (press(), answer())
            if cmd == "release":
                return lambda answer: (release(), answer())
            hold = self._hold(request)

            def tap(answer):
                press()
                self._later(hold, lambda: (release(), answer()))
            return tap
        if cmd == "strip":
            index, value, hold = self.strip(request), self._value(request), self._hold(request)

            def strip(answer):
                d.move_strip(index, value)
                self._later(hold, lambda: (d.touch_strip(index, False), answer()))
            return strip
        if cmd == "strip_touch":
            index, touched = self.strip(request), _truth(request.get("touched", True))
            return lambda answer: (d.touch_strip(index, touched), answer())
        if cmd == "strip_move":
            index, value = self.strip(request), self._value(request)
            return lambda answer: (d.move_strip(index, value), answer())
        if cmd == "encoder":
            control, delta = self.encoder(request.get("name")), _int(request, "delta")
            return lambda answer: (d.turn_encoder(control.key, delta), answer())
        if cmd == "encoder_touch":
            control, touched = self.encoder(request.get("name")), _truth(request.get("touched", True))
            if not hasattr(d, "can_touch") or not d.can_touch(control):
                raise ScriptError(f"the encoder {request.get('name')!r} is not touch-sensitive on this model")
            return lambda answer: (d.touch_encoder(control.key, touched), answer())
        if cmd == "encoder_push":
            control = self.encoder(request.get("name"))
            push = d.push_of(control) if hasattr(d, "push_of") else None
            if push is None:
                raise ScriptError(f"the encoder {request.get('name')!r} has no push on this model")
            hold = self._hold(request)

            def push_it(answer):
                d.press_button(push.key)
                self._later(hold, lambda: (d.release_button(push.key), answer()))
            return push_it
        if cmd == "screenshot":
            path = request.get("path")
            if not path:
                raise ScriptError("missing 'path'")
            if self.screenshot is None:
                raise ScriptError("no screenshot without the GUI (--no-gui)")
            return lambda answer: (self.screenshot(path), answer({"path": path}))
        if cmd == "dump":
            return lambda answer: answer({"state": self.dump()})
        if cmd == "dump_since":
            since = request.get("since")
            if since is not None:
                since = _int(request, "since")
                if since not in self._snapshots:
                    raise ScriptError(f"no dump {since} (kept: {sorted(self._snapshots)})")
            return lambda answer: answer(self.dump_since(since))
        if cmd == "wait_idle":
            ms = _int(request, "ms")
            timeout = _int(request, "timeout", DEFAULT_WAIT_TIMEOUT_MS)
            mode = request.get("mode", "state")
            if mode not in ("state", "midi"):
                raise ScriptError(f"'mode' is \"state\" or \"midi\", not {mode!r}")
            return lambda answer: self._wait_idle(ms / 1000.0, timeout / 1000.0, mode, answer)
        if cmd == "targets":
            return lambda answer: answer({"targets": self.valid_targets()})
        if cmd == "help":
            return lambda answer: answer({"commands": COMMANDS})
        if cmd == "quit":
            gone = _truth(request.get("gone", True))

            def quit_it(answer):
                answer({"gone": gone})
                if self.quit_hook:
                    self.loop.post(lambda: self.quit_hook(gone))
            return quit_it
        raise ScriptError(f"unknown command {cmd!r}; commands: {', '.join(COMMANDS)}")

    @staticmethod
    def _value(request: dict) -> int:
        value = _int(request, "value")
        if not 0 <= value <= 127:
            raise ScriptError(f"'value' must be 0..127, got {value}")
        return value

    # Dumps

    def dump(self) -> dict:
        state = self.device.dump_state()
        self._dump_id += 1
        state["id"] = self._dump_id
        self._snapshots[self._dump_id] = sim_state.entities(state)
        for old in [k for k in self._snapshots if k <= self._dump_id - SNAPSHOTS]:
            del self._snapshots[old]
        return state

    def dump_since(self, since: int | None) -> dict:
        if since is None:
            since = self._dump_id if self._dump_id in self._snapshots else None
        base = self._snapshots.get(since, {}) if since is not None else {}
        state = self.dump()
        return {"id": state["id"], "since": since, "time": state["time"],
                "changes": sim_state.changes(base, self._snapshots[state["id"]])}

    def _wait_idle(self, idle: float, timeout: float, mode: str, answer) -> None:
        """Answer once nothing changed for ``idle`` seconds: "state" (default) the state as the dump
        shows it (the JAM's core repeats the level meters all the time, so MIDI never stops),
        "midi" no MIDI from the host at all."""
        clock = self.device.clock
        start = clock()
        seen = {"state": None, "changed": start}

        def check():
            now = clock()
            if mode == "midi":
                last = getattr(self.device, "last_receive", None)
                quiet = now - last if last is not None else float("inf")
            else:
                # The state must stay the same for the whole time (at least ``idle`` from now)
                current = sim_state.entities(self.device.dump_state())
                if current != seen["state"]:
                    if seen["state"] is not None:
                        seen["changed"] = now
                    seen["state"] = current
                quiet = now - seen["changed"]
            if quiet >= idle:
                # idle_ms: since the last change (null: no MIDI from the host yet, mode "midi")
                answer({"mode": mode, "idle_ms": round(quiet * 1000) if quiet != float("inf") else None,
                        "waited_ms": round((now - start) * 1000)})
            elif now - start >= timeout:
                what = "MIDI from the host" if mode == "midi" else "state changes"
                answer({"mode": mode, "waited_ms": round((now - start) * 1000)},
                       error=f"timeout: {what} within the last {idle * 1000:.0f} ms")
            else:
                self.loop.call_later(min(idle - quiet, 0.01), check)
        check()


class ControlServer:
    """The Unix socket: one thread per connection reads the lines, the loop runs each request,
    the connection waits for its response before it reads the next line."""

    def __init__(self, path: str, loop, controller: Controller):
        self.path = path
        self.loop = loop
        self.controller = controller
        self._sock: socket.socket | None = None
        self._stopped = False

    def start(self) -> None:
        if os.path.exists(self.path):
            probe = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            probe.settimeout(0.5)
            try:
                probe.connect(self.path)
                raise OSError(f"{self.path} is in use by another simulator")
            except (ConnectionRefusedError, FileNotFoundError):
                os.unlink(self.path)
            finally:
                probe.close()
        self._sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self._sock.bind(self.path)
        self._sock.listen(4)
        threading.Thread(target=self._accept, name="control-accept", daemon=True).start()

    def stop(self) -> None:
        self._stopped = True
        if self._sock is not None:
            try:
                self._sock.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
            self._sock.close()
            self._sock = None
            try:
                os.unlink(self.path)
            except OSError:
                pass

    def _accept(self) -> None:
        sock = self._sock
        while not self._stopped and sock is not None:
            try:
                conn, _ = sock.accept()
            except OSError:
                return
            threading.Thread(target=self._serve, args=(conn,), name="control-conn", daemon=True).start()

    def _serve(self, conn: socket.socket) -> None:
        lock = threading.Lock()

        def send(response: dict) -> None:
            with lock:
                try:
                    conn.sendall((json.dumps(response, ensure_ascii=False) + "\n").encode())
                except OSError:
                    pass

        with conn, conn.makefile("r", encoding="utf-8") as lines:
            for line in lines:
                if not line.strip():
                    continue
                try:
                    request = json.loads(line)
                except ValueError as ex:
                    send({"ok": False, "error": f"not JSON: {ex}"})
                    continue
                done = threading.Event()

                def reply(response: dict, done=done) -> None:
                    send(response)
                    done.set()
                self.loop.post(lambda request=request, reply=reply: self.controller.handle(request, reply))
                while not done.wait(0.5):
                    if self._stopped:
                        return


class Session:
    """What a run does besides showing the device: the scripted actions (``args.actions``), the
    ``--dump`` file (at the end and on SIGUSR1) and the ``--control`` socket."""

    def __init__(self, controller: Controller, args):
        self.controller = controller
        self.args = args
        self.server: ControlServer | None = None
        self.requests = [a.request() for a in getattr(args, "actions", [])]

    def check(self) -> None:
        """Raise ScriptError for an action with an unknown target (before anything runs)."""
        for request in self.requests:
            try:
                self.controller.check(request)
            except ScriptError as ex:
                raise ScriptError(f"{request.get('cmd')} {request.get('target', request.get('n', ''))}: {ex}") from None

    def start(self) -> None:
        loop = self.controller.loop
        if getattr(self.args, "dump", None):
            signal.signal(signal.SIGUSR1, lambda *_: loop.post(self.write_dump))
        if getattr(self.args, "control", None):
            self.server = ControlServer(self.args.control, loop, self.controller)
            try:
                self.server.start()
            except OSError as ex:
                self.server = None
                raise SystemExit(f"--control {self.args.control}: {ex}") from None
            if self.controller.log:
                self.controller.log(f"control: listening on {self.args.control}")
        if self.requests:
            loop.call_later(getattr(self.args, "action_delay", 0.0), lambda: self._run_action(0))

    def _run_action(self, index: int) -> None:
        if index >= len(self.requests):
            return
        log = self.controller.log

        def done(response: dict) -> None:
            if not response.get("ok") and log:
                log(f"action failed: {response.get('error')}")
            self.controller.loop.call_later(getattr(self.args, "action_gap", 0.2), lambda: self._run_action(index + 1))
        self.controller.handle(self.requests[index], done)

    def write_dump(self) -> None:
        path = getattr(self.args, "dump", None)
        if path:
            sim_state.write_dump(path, self.controller.device.dump_state())
            if self.controller.log:
                self.controller.log(f"dump: {path}")

    def finish(self) -> None:
        """At the end (before the device detaches): the dump file, the socket closed."""
        if self.server is not None:
            self.server.stop()
            self.server = None
        if getattr(self.args, "dump", None):
            self.write_dump()
            print(f"dump: {self.args.dump}")
