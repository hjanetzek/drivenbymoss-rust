#!/usr/bin/env python3
# Copyright (c) 2026 Hannes Janetzek
# Licensed under LGPLv3 - http://www.gnu.org/licenses/lgpl-3.0.txt

"""The client of a simulator's control socket (``--control PATH``, README "Control socket"):
runs commands one after another over one connection and prints each response as a JSON line.

    maschine_sim_ctl.py --control /tmp/jam.sock tap pad:3,2 hold=600 wait_idle 200 dump

A command word starts a command; the words after it are its arguments, by position (see
POSITIONAL) or as key=value; a word starting with "{" is a raw JSON request. The exit status is 1
if a command failed (the commands after it are not sent), 2 if the socket can't be reached.

As a module (standalone, only the standard library):

    from maschine_sim_ctl import SimControl
    with SimControl("/tmp/jam.sock") as sim:
        sim.request("tap", target="pad:3,2", hold=600)
        state = sim.request("dump")["state"]
"""

import argparse
import json
import socket
import sys

# The arguments of the commands by position
POSITIONAL = {
    "press": ("target",), "release": ("target",), "tap": ("target", "hold"),
    "strip": ("n", "value", "hold"), "strip_touch": ("n", "touched"), "strip_move": ("n", "value"),
    "encoder": ("name", "delta"), "encoder_touch": ("name", "touched"), "encoder_push": ("name", "hold"),
    "screenshot": ("path",), "dump": (), "dump_since": ("since",), "wait_idle": ("ms", "timeout", "mode"),
    "targets": (), "help": (), "quit": ("gone",),
}


class ControlError(RuntimeError):
    pass


class SimControl:
    """One connection to the control socket; ``request`` sends a request and returns the response
    (a dict with "ok")."""

    def __init__(self, path: str, timeout: float | None = 60.0):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(timeout)
        self.sock.connect(path)
        self._lines = self.sock.makefile("r", encoding="utf-8")

    def send(self, request: dict) -> dict:
        self.sock.sendall((json.dumps(request) + "\n").encode())
        line = self._lines.readline()
        if not line:
            raise ControlError("the simulator closed the connection")
        return json.loads(line)

    def request(self, cmd: str, **args) -> dict:
        return self.send(dict(args, cmd=cmd))

    def close(self) -> None:
        self._lines.close()
        self.sock.close()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()


def _value(text: str):
    try:
        return int(text)
    except ValueError:
        pass
    if text.lower() in ("true", "false"):
        return text.lower() == "true"
    return text


def parse_commands(words: list[str]) -> list[dict]:
    """The command line's words as requests."""
    requests: list[dict] = []
    for word in words:
        if word.startswith("{"):
            requests.append(json.loads(word))
            continue
        if word in POSITIONAL:
            requests.append({"cmd": word})
            continue
        if not requests or "cmd" not in requests[-1] or requests[-1]["cmd"] not in POSITIONAL:
            raise ValueError(f"{word!r}: expected a command ({', '.join(POSITIONAL)})")
        request = requests[-1]
        key, eq, value = word.partition("=")
        if eq and key.isidentifier():
            request[key] = _value(value)
            continue
        free = [k for k in POSITIONAL[request["cmd"]] if k not in request]
        if not free:
            raise ValueError(f"{word!r}: too many arguments for {request['cmd']} ({' '.join(POSITIONAL[request['cmd']])})")
        request[free[0]] = word if free[0] in ("target", "name", "path") else _value(word)
    return requests


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description="Send commands to a simulator's control socket (--control PATH)",
                                     epilog="commands: " + ", ".join(f"{c} {' '.join(a)}".strip() for c, a in POSITIONAL.items()))
    parser.add_argument("--control", required=True, metavar="PATH", help="the simulator's control socket")
    parser.add_argument("--pretty", action="store_true", help="indented JSON")
    parser.add_argument("--keep-going", action="store_true", help="go on after a failed command")
    parser.add_argument("--timeout", type=float, default=60.0, help="seconds to wait for a response (default 60)")
    parser.add_argument("commands", nargs=argparse.REMAINDER)
    args = parser.parse_args(argv)
    try:
        requests = parse_commands(args.commands)
    except ValueError as ex:
        parser.error(str(ex))
    try:
        sim = SimControl(args.control, args.timeout)
    except OSError as ex:
        print(f"{args.control}: {ex}", file=sys.stderr)
        return 2
    status = 0
    with sim:
        for request in requests:
            try:
                response = sim.send(request)
            except (OSError, ControlError) as ex:
                print(f"{request.get('cmd')}: {ex}", file=sys.stderr)
                return 2
            print(json.dumps(response, ensure_ascii=False, indent=1 if args.pretty else None), flush=True)
            if not response.get("ok"):
                status = 1
                if not args.keep_going:
                    break
    return status


if __name__ == "__main__":
    sys.exit(main())
