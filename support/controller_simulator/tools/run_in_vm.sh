#!/bin/sh
# Copyright (c) 2026 Hannes Janetzek
# Licensed under LGPLv3 - http://www.gnu.org/licenses/lgpl-3.0.txt
#
# Copy the controller simulators (this support/controller_simulator tree) to a machine over
# ssh/scp, e.g. a zynthian VM, and optionally start one there (README "In a VM"):
#
#   run_in_vm.sh [-p PORT] [-d REMOTE_DIR] [-i IDENTITY] USER@HOST [-- SIMULATOR ARGS]
#
#   run_in_vm.sh -p 2222 root@localhost -- --model jam --suffix "" --no-gui --control /tmp/jam.sock
#
# REMOTE_DIR defaults to "controller_simulator" (in the remote home). With arguments after "--",
# run.sh runs there in the foreground (Ctrl-C stops it, the simulator sends gone).
set -eu
here="$(cd "$(dirname "$0")/.." && pwd)"
port=22
dir=controller_simulator
identity=
usage() {
    echo "usage: $0 [-p PORT] [-d REMOTE_DIR] [-i IDENTITY] USER@HOST [-- SIMULATOR ARGS]" >&2
    exit 2
}
while getopts p:d:i:h opt; do
    case "$opt" in
        p) port="$OPTARG" ;;
        d) dir="$OPTARG" ;;
        i) identity="$OPTARG" ;;
        *) usage ;;
    esac
done
shift $((OPTIND - 1))
[ $# -ge 1 ] || usage
host="$1"
shift
if [ $# -gt 0 ]; then
    [ "$1" = "--" ] || usage
    shift
fi
ssh_opts="-p $port"
scp_opts="-P $port"
if [ -n "$identity" ]; then
    ssh_opts="$ssh_opts -i $identity"
    scp_opts="$scp_opts -i $identity"
fi

# shellcheck disable=SC2086,SC2029 # the options are words; $dir expands here on purpose
ssh $ssh_opts "$host" "mkdir -p '$dir'"
# shellcheck disable=SC2086
scp -q -r $scp_opts "$here/run.sh" "$here/maschine_simulator" "$here/midi_simulator" "$here/sim_common" "$here/tools" \
    "$here/README.md" "$host:$dir/"
echo "copied to $host:$dir"
[ $# -gt 0 ] || exit 0

# The simulator's arguments, quoted for the remote shell
args=
for arg in "$@"; do
    args="$args '$(printf '%s' "$arg" | sed "s/'/'\\\\''/g")'"
done
# shellcheck disable=SC2086
exec ssh -t $ssh_opts "$host" "cd '$dir' && exec ./run.sh$args"
