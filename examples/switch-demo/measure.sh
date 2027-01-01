#!/usr/bin/env bash
# How long a switch-off takes, measured rather than guessed.
#
# Runs the whole path N times against the gateway's switch interface: compile and sign a
# plan, promote it, perform the step, read the system back, write the receipt. Reports
# the distribution rather than an average, because the number anybody cares about during
# an incident is the slow one.
#
#   ./measure.sh [runs]
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
exec node "$here/measure.mjs" "${1:-20}"
