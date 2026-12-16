# Copyright (c) 2026 Hannes Janetzek
# Licensed under LGPLv3 - http://www.gnu.org/licenses/lgpl-3.0.txt

"""The scripting of the simulators: the --tap / --latch / --strip parsing, the control commands
(sim_common.control) on the device models with a manual loop, the state dump, dump_since,
wait_idle, the client, and runs with the control socket and SIGUSR1 (--no-gui, and offscreen with
PySide6). No ALSA (--no-alsa)."""

import json
import os
import signal
import subprocess
import sys
import tempfile
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.join(HERE, "..")
sys.path.insert(0, ROOT)
sys.path.insert(0, os.path.join(ROOT, "tools"))

import maschine_sim_ctl  # noqa: E402
from maschine_simulator import main as maschine_main  # noqa: E402
from maschine_simulator import ni  # noqa: E402
from maschine_simulator.device import MaschineDevice  # noqa: E402
from midi_simulator import DEVICES  # noqa: E402
from sim_common import script, state  # noqa: E402
from sim_common.control import Controller  # noqa: E402
from sim_common.script import Action, ScriptError  # noqa: E402

try:
    import PySide6  # noqa: F401
    HAVE_QT = True
except ImportError:
    HAVE_QT = False


class ManualLoop:
    """call_later / post on a manual clock (also the device's clock)."""

    def __init__(self):
        self.now = 0.0
        self.timers: list[tuple[float, int, object]] = []
        self.count = 0
        self.quitted = False

    def clock(self) -> float:
        return self.now

    def call_later(self, seconds, fn):
        self.count += 1
        self.timers.append((self.now + seconds, self.count, fn))

    def post(self, fn):
        fn()

    def quit(self, code=0):
        self.quitted = True

    def advance(self, seconds: float) -> None:
        end = self.now + seconds
        while True:
            due = sorted(t for t in self.timers if t[0] <= end)
            if not due:
                break
            self.timers.remove(due[0])
            self.now = max(self.now, due[0][0])
            due[0][2]()
        self.now = end


class Fixture(unittest.TestCase):
    def make(self, model):
        self.loop = ManualLoop()
        self.sent: list[tuple[float, bytes]] = []
        if model in DEVICES:
            device = DEVICES[model](send=lambda data, port: self.sent.append((self.loop.now, data)), clock=self.loop.clock)
        else:
            device = MaschineDevice(model, send=lambda data, port: self.sent.append((self.loop.now, data)), clock=self.loop.clock)
        self.device = device
        self.controller = Controller(device, self.loop, quit=lambda gone: self.loop.quit())
        self.responses: list[tuple[float, dict]] = []
        return device

    def call(self, **request) -> dict:
        before = len(self.responses)
        self.controller.handle(request, lambda r: self.responses.append((self.loop.now, r)))
        return self.responses[before][1] if len(self.responses) > before else None


class ParseTest(unittest.TestCase):
    def test_actions_in_order(self):
        args = maschine_main.parse_args(["--model", "jam", "--latch", "Select", "--tap", "Song", "--tap", "pad:8,1@600ms",
                                         "--strip", "3:100@0.5s", "--tap", "Scene 1@1s", "--action-gap", "0.3"])
        self.assertEqual(args.actions, [Action("latch", "Select"), Action("tap", "Song"), Action("tap", "pad:8,1", 0.6),
                                        Action("strip", "3", 0.5, 100), Action("tap", "Scene 1", 1.0)])
        self.assertEqual(args.action_gap, 0.3)
        self.assertEqual(args.action_delay, 1.5)
        self.assertEqual([a.request() for a in args.actions[:4]],
                         [{"cmd": "press", "target": "Select"}, {"cmd": "tap", "target": "Song", "hold": 0},
                          {"cmd": "tap", "target": "pad:8,1", "hold": 600}, {"cmd": "strip", "n": 3, "value": 100, "hold": 500}])

    def test_durations_and_errors(self):
        self.assertEqual(script.parse_duration("600ms"), 0.6)
        self.assertEqual(script.parse_duration("1.5s"), 1.5)
        for bad in ("600", "1.5 m", "-3ms", "s"):
            with self.assertRaises(ScriptError):
                script.parse_duration(bad)
        for kind, text in (("latch", "Select@600ms"), ("strip", "1:200"), ("strip", "x:1"), ("tap", "@1s"), ("tap", "Song@1")):
            with self.assertRaises(ScriptError):
                script.parse_action(kind, text)
        with self.assertRaises(SystemExit), open(os.devnull, "w") as null:
            stderr, sys.stderr = sys.stderr, null
            try:
                maschine_main.parse_args(["--latch", "Select@1s"])
            finally:
                sys.stderr = stderr

    def test_client_commands(self):
        self.assertEqual(maschine_sim_ctl.parse_commands(
            ["tap", "pad:3,2", "hold=600", "wait_idle", "200", "timeout=5000", "strip", "1", "90", "encoder", "Knob 1", "-2",
             "encoder_touch", "Encoder", "on", "dump_since", "quit", "gone=false", '{"cmd": "dump"}']),
            [{"cmd": "tap", "target": "pad:3,2", "hold": 600}, {"cmd": "wait_idle", "ms": 200, "timeout": 5000},
             {"cmd": "strip", "n": 1, "value": 90}, {"cmd": "encoder", "name": "Knob 1", "delta": -2},
             {"cmd": "encoder_touch", "name": "Encoder", "touched": "on"}, {"cmd": "dump_since"},
             {"cmd": "quit", "gone": False}, {"cmd": "dump"}])
        with self.assertRaises(ValueError):
            maschine_sim_ctl.parse_commands(["pad:3,2"])
        with self.assertRaises(ValueError):
            maschine_sim_ctl.parse_commands(["dump", "x"])


class CommandTest(Fixture):
    def test_jam_pad_tap_with_hold(self):
        self.make("jam")
        # Row 1 is the top row: pad:1,1 = BtnA1 (note 0x5C), pad:8,1 = BtnA8 (note 0x24, bottom left)
        self.assertEqual(self.call(cmd="tap", target="pad:1,1"), {"cmd": "tap", "ok": True})
        self.assertEqual(self.sent, [(0.0, bytes([0x90, 0x5C, script_velocity()])), (0.0, b"\x80\x5C\x00")])
        self.sent.clear()
        self.assertIsNone(self.call(cmd="tap", target="pad:8,1", hold=600, id=7))
        self.assertEqual(self.sent, [(0.0, bytes([0x90, 0x24, script_velocity()]))])
        self.loop.advance(0.5)
        self.assertEqual(len(self.sent), 1)
        self.loop.advance(0.2)
        self.assertEqual(self.sent[1], (0.6, b"\x80\x24\x00"))
        self.assertEqual(self.responses[-1], (0.6, {"cmd": "tap", "id": 7, "ok": True}))

    def test_mk2_pads_buttons_and_encoders(self):
        d = self.make("mk2")
        # The Mk2's pad 1 is at the bottom left: pad:4,1; pad 16 at the top right: pad:1,4
        for target, template in (("pad:4,1", "Pad1"), ("pad:1,4", "Pad16")):
            self.sent.clear()
            self.call(cmd="press", target=target)
            self.assertEqual(self.sent[0][1][:2], bytes([0x90 | d.inputs[template].channel, d.inputs[template].number]))
        self.assertEqual(state.pad_grid(d.controls)[3][0].template, "Pad1")
        self.sent.clear()
        self.call(cmd="encoder", name="Knob 3", delta=-2)
        self.call(cmd="encoder", name="Encoder", delta=1)
        self.assertEqual(self.call(cmd="encoder_push", name="Encoder", hold=100), None)
        self.loop.advance(0.1)
        push = d.inputs["Push"]
        self.assertEqual([m for _, m in self.sent], [bytes([0xB0, 72, 126]), bytes([0xB0, d.inputs["Dial"].number, 1]),
                                                    bytes([0xB0 | push.channel, push.number, push.on]),
                                                    bytes([0xB0 | push.channel, push.number, push.off])])
        response = self.call(cmd="encoder_touch", name="Knob 1", touched=True)
        self.assertFalse(response["ok"])
        self.assertIn("not touch-sensitive", response["error"])

    def test_strip_ccs(self):
        self.make("jam")
        self.call(cmd="strip", n=2, value=90)
        self.assertEqual([m for _, m in self.sent], [b"\xB0\x15\x7F", b"\xB0\x09\x5A", b"\xB0\x15\x00"])
        self.sent.clear()
        self.call(cmd="strip", n=1, value=10, hold=300)
        self.loop.advance(0.3)
        self.assertEqual(self.sent, [(0.0, b"\xB0\x14\x7F"), (0.0, b"\xB0\x08\x0A"), (0.3, b"\xB0\x14\x00")])
        self.assertFalse(self.call(cmd="strip", n=9, value=1)["ok"])

    def test_mk3_strip(self):
        d = self.make("mk3")
        self.call(cmd="strip_move", n=1, value=64)
        self.assertEqual(self.sent[-1][1], bytes([0xB0, d.inputs["Touchstrip"].number, 64]))
        self.make("mk2")
        self.assertIn("none on this model", self.call(cmd="strip", n=1, value=1)["error"])

    def test_unknown_targets(self):
        self.make("jam")
        response = self.call(cmd="tap", target="Bogus")
        self.assertFalse(response["ok"])
        self.assertIn("no button 'Bogus'", response["error"])
        self.assertIn("pad:R,C with R 1..8, C 1..8", response["error"])
        self.assertIn("'Scene 1'", response["error"])
        self.assertIn("no pad", self.call(cmd="tap", target="pad:9,1")["error"])
        self.assertIn("unknown command", self.call(cmd="jump")["error"])
        self.assertIn("no encoder", self.call(cmd="encoder", name="Knob 1", delta=1)["error"])
        self.assertIn("without the GUI", self.call(cmd="screenshot", path="/tmp/x.png")["error"])
        self.assertEqual(self.sent, [])
        # Labels still work (the old --tap LABEL): "1" is the first scene button
        self.call(cmd="tap", target="1")
        self.assertEqual(self.sent[0][1], b"\xB0\x50\x7F")

    def test_quit(self):
        self.make("jam")
        self.assertEqual(self.call(cmd="quit", gone=False), {"cmd": "quit", "ok": True, "gone": False})
        self.assertTrue(self.loop.quitted)


def script_velocity() -> int:
    from sim_common import control
    return control.PAD_VELOCITY


class DumpTest(Fixture):
    def test_jam_dump(self):
        d = self.make("jam")
        d.attach()
        d.receive(b"\x90\x5C\x2A")  # top left pad
        d.receive(b"\x90\x24\x1E")  # bottom left pad
        d.receive(b"\xB0\x50\x06")  # scene 1
        d.receive(b"\xB0\x1E\x7F")  # Song
        d.receive(ni.JAM_HEADER + bytes([ni.JAM_STRIP_SETUP]) + bytes([1, 6, 3, 30] + [0, 0] * 6) + b"\xF7")
        d.receive(ni.JAM_HEADER + bytes([ni.JAM_STRIP_DUAL_VALUES]) + bytes([0, 127] + [0] * 6) + b"\xF7")
        d.receive(b"\xB0\x08\x7F")  # strip 1 value
        d.receive(b"\xB0\x40\x40")  # left meter
        self.call(cmd="press", target="Select")
        dump = d.dump_state()
        self.assertEqual((dump["format"], dump["version"], dump["model"], dump["attached"]), ("dbm-sim-state", 1, "jam", True))
        self.assertEqual(len(dump["pads"]), 8)
        self.assertEqual(dump["pads"][0][0], {"value": 0x2A, "rgb": state.hex_rgb(ni.PALETTE[0x2A]), "pressed": False})
        self.assertEqual(dump["pads"][7][0]["value"], 0x1E)
        self.assertEqual(dump["buttons"]["Scene 1"], {"value": 6, "palette": True, "led": True, "rgb": "#ff0000", "pressed": False})
        self.assertEqual(dump["buttons"]["Song"]["rgb"], "#ebebe1")
        self.assertTrue(dump["buttons"]["Select"]["pressed"])
        self.assertEqual(dump["strips"][0]["type"], "dot")
        self.assertEqual(dump["strips"][0]["colour"], 6)
        self.assertEqual(dump["strips"][0]["value"], 127)
        self.assertEqual(dump["strips"][0]["leds"][-1], "#ff0000")
        self.assertEqual((dump["strips"][1]["type"], dump["strips"][1]["dual_value"]), ("dual", 127))
        self.assertEqual(dump["meters"], [{"value": 64, "leds": 4}, {"value": 0, "leds": 0}])
        self.assertNotIn("displays", dump)
        # The file: JSON, a line per pad row / button / strip
        with tempfile.TemporaryDirectory() as tmp:
            path = os.path.join(tmp, "jam.json")
            state.write_dump(path, dump)
            with open(path, encoding="utf-8") as f:
                text = f.read()
            self.assertEqual(json.loads(text), dump)
            self.assertIn('\n  "Song": {', text)

    def test_mk2_displays_and_encoders(self):
        d = self.make("mk2")
        d.receive(ni.MCU_HEADER + bytes([0x14, 0x12, 0]) + b"Synth  Drums" + b"\xF7")
        d.receive(ni.DBM_HEADER + bytes([0x10, 0]) + b">Volume Pan" + b"\xF7")
        dump = self.call(cmd="dump")["state"]
        self.assertEqual(dump["id"], 1)
        self.assertEqual(len(dump["displays"]), 2)
        self.assertTrue(dump["displays"][0]["labels"].startswith(">Volume Pan"))
        self.assertTrue(dump["displays"][0]["lines"][0].startswith("Synth  Drums"))
        self.assertEqual(len(dump["displays"][1]["lines"]), 2)
        self.assertEqual(list(dump["encoders"]), [f"Knob {i}" for i in range(1, 9)] + ["Encoder"])
        self.assertEqual(dump["encoders"]["Encoder"], {"touch": False, "touched": False, "push": "Encoder push"})
        self.assertIn("Display button 1", dump["buttons"])

    def test_dump_since(self):
        d = self.make("jam")
        first = self.call(cmd="dump_since")
        self.assertEqual(first["since"], None)
        self.assertIn("pad:8,8", first["changes"])
        d.receive(b"\x90\x5C\x2A")
        d.receive(b"\xB0\x50\x06")
        self.call(cmd="press", target="pad:2,3")
        second = self.call(cmd="dump_since")
        self.assertEqual((second["id"], second["since"]), (first["id"] + 1, first["id"]))
        self.assertEqual(sorted(second["changes"]), ["button:Scene 1", "pad:1,1", "pad:2,3"])
        self.assertEqual(second["changes"]["pad:1,1"]["value"], 0x2A)
        self.assertTrue(second["changes"]["pad:2,3"]["pressed"])
        self.assertEqual(self.call(cmd="dump_since")["changes"], {})
        d.receive(b"\xB0\x40\x7F")
        self.assertEqual(list(self.call(cmd="dump_since", since=first["id"])["changes"]),
                         ["pad:1,1", "pad:2,3", "button:Scene 1", "meter:1"])
        self.assertIn("no dump 99", self.call(cmd="dump_since", since=99)["error"])

    def test_midi_simulator_dump(self):
        d = self.make("lppromk3")
        dump = d.dump_state()
        self.assertEqual(dump["model"], "lppromk3")
        self.assertEqual((len(dump["pads"]), len(dump["pads"][0])), (8, 8))
        self.assertIn("Session", dump["buttons"])
        self.assertTrue(self.call(cmd="tap", target="pad:1,1")["ok"])


class WaitIdleTest(Fixture):
    def test_state_settles(self):
        d = self.make("jam")
        self.assertIsNone(self.call(cmd="wait_idle", ms=200))
        self.loop.advance(0.1)
        d.receive(b"\x90\x5C\x2A")  # a change: the wait goes on
        self.loop.advance(0.15)
        self.assertEqual(self.responses, [])
        self.loop.advance(0.1)
        at, response = self.responses[0]
        self.assertEqual((response["ok"], response["mode"]), (True, "state"))
        self.assertAlmostEqual(at, 0.3, delta=0.011)
        self.assertGreaterEqual(response["idle_ms"], 200)

    def test_repeated_midi_and_midi_mode(self):
        d = self.make("jam")
        # No MIDI yet: "midi" answers at once
        self.assertEqual(self.call(cmd="wait_idle", ms=100, mode="midi"),
                         {"cmd": "wait_idle", "ok": True, "mode": "midi", "idle_ms": None, "waited_ms": 0})
        # The core repeats the meters (unchanged): the state settles, the MIDI doesn't
        d.receive(b"\xB0\x40\x00")
        self.call(cmd="wait_idle", ms=100)
        self.call(cmd="wait_idle", ms=100, mode="midi", timeout=300)
        for _ in range(25):
            d.receive(b"\xB0\x40\x00")
            self.loop.advance(0.02)
        self.assertEqual(len(self.responses), 3)
        (at1, state), (_, midi) = self.responses[1], self.responses[2]
        self.assertTrue(state["ok"])
        self.assertAlmostEqual(at1, 0.1, delta=0.021)
        self.assertFalse(midi["ok"])
        self.assertIn("timeout: MIDI from the host", midi["error"])
        self.assertIn("'mode'", self.call(cmd="wait_idle", ms=1, mode="x")["error"])


def _no_qt_env() -> dict:
    """An environment in which importing PySide6 fails."""
    blocker = tempfile.mkdtemp()
    os.makedirs(os.path.join(blocker, "PySide6"))
    with open(os.path.join(blocker, "PySide6", "__init__.py"), "w") as f:
        f.write("raise ImportError('PySide6 blocked by the test')\n")
    return dict(os.environ, PYTHONPATH=blocker)


class RunTest(unittest.TestCase):
    """The simulator as a process: the control socket, SIGUSR1 and the dump at the end."""

    def start(self, *extra, env=None):
        self.tmp = tempfile.mkdtemp(prefix="simscript")
        self.sock = os.path.join(self.tmp, "c.sock")
        self.dump = os.path.join(self.tmp, "state.json")
        self.proc = subprocess.Popen([sys.executable, "-m", "maschine_simulator", "--no-alsa", "--control", self.sock,
                                      "--dump", self.dump, "--quit-after", "30", *extra],
                                     cwd=ROOT, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        self.addCleanup(self._stop)
        deadline = time.monotonic() + 15
        while not os.path.exists(self.sock):
            if self.proc.poll() is not None or time.monotonic() > deadline:
                self.fail(f"no control socket: {self.proc.communicate()[0]}")
            time.sleep(0.05)

    def _stop(self):
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait()

    def ctl(self, *words) -> tuple[int, list[dict]]:
        result = subprocess.run([sys.executable, os.path.join(ROOT, "tools", "maschine_sim_ctl.py"), "--control", self.sock, *words],
                                capture_output=True, text=True, timeout=30)
        return result.returncode, [json.loads(line) for line in result.stdout.splitlines()]

    def usr1_dump(self) -> dict:
        if os.path.exists(self.dump):
            os.unlink(self.dump)
        self.proc.send_signal(signal.SIGUSR1)
        deadline = time.monotonic() + 10
        while not os.path.exists(self.dump):
            self.assertLess(time.monotonic(), deadline, "no dump after SIGUSR1")
            time.sleep(0.05)
        with open(self.dump, encoding="utf-8") as f:
            return json.load(f)

    def check_run(self, model: str, gui: bool):
        self.start("--model", model, *(() if gui else ("--no-gui",)), "--tap", "pad:2,1@300ms", "--action-delay", "0.1",
                   env=dict(os.environ, QT_QPA_PLATFORM="offscreen") if gui else _no_qt_env())
        # The scripted tap runs first (a connection's commands come after it here, it's quick)
        time.sleep(0.6)
        status, responses = self.ctl("press", "pad:1,2", "encoder", "Encoder", "1", "wait_idle", "50", "dump",
                                     "screenshot", os.path.join(self.tmp, "shot.png"))
        self.assertEqual([r["ok"] for r in responses], [True, True, True, True, gui], responses)
        self.assertEqual(status, 0 if gui else 1)
        dump = responses[3]["state"]
        self.assertEqual(dump["model"], model)
        self.assertTrue(dump["pads"][0][1]["pressed"])
        self.assertFalse(dump["pads"][1][0]["pressed"])
        if gui:
            self.assertTrue(os.path.getsize(os.path.join(self.tmp, "shot.png")) > 1000)
        # SIGUSR1, twice (the file is replaced)
        first = self.usr1_dump()
        self.assertTrue(first["pads"][0][1]["pressed"])
        self.ctl("release", "pad:1,2")
        self.assertFalse(self.usr1_dump()["pads"][0][1]["pressed"])
        os.unlink(self.dump)
        status, responses = self.ctl("quit")
        self.assertEqual(responses, [{"cmd": "quit", "ok": True, "gone": True}])
        output, _ = self.proc.communicate(timeout=20)
        self.assertEqual(self.proc.returncode, 0, output)
        with open(self.dump, encoding="utf-8") as f:
            self.assertEqual(json.load(f)["model"], model)
        self.assertNotIn("Traceback", output)
        self.assertFalse(os.path.exists(self.sock))
        return output

    def test_no_gui(self):
        output = self.check_run("jam", gui=False)
        self.assertNotIn("PySide6", output)

    def test_no_gui_mk2(self):
        self.check_run("mk2", gui=False)

    @unittest.skipUnless(HAVE_QT, "needs PySide6")
    def test_offscreen(self):
        self.check_run("jam", gui=True)

    def test_unknown_target_fails_at_start(self):
        result = subprocess.run([sys.executable, "-m", "maschine_simulator", "--no-alsa", "--no-gui", "--model", "jam",
                                 "--tap", "Bogus"], cwd=ROOT, capture_output=True, text=True, timeout=30, env=_no_qt_env())
        self.assertEqual(result.returncode, 2)
        self.assertIn("no button 'Bogus'", result.stderr)
        self.assertIn("'Song'", result.stderr)


if __name__ == "__main__":
    unittest.main()
