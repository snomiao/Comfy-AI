#!/bin/sh
# Starts the command under test for one parity case:
#
#   sh rs/parity/run.sh <command> [args...]
#
# Without COMFY_PARITY_SCENE it runs the command as it is. With it, the case
# talks to a stand-in daemon: rs/parity/stand-in.mjs (see there for the
# scene) is started under bun in COMFY_PARITY_DIR, a directory of the case's
# <ROOT>, so that the case's .env or bunfig.toml reach the command and not
# the stand-in, and it runs the command in the case's directory.
#
# COMFY_PARITY_UMASK=<mask> runs the command with that umask.
set -eu
if [ -n "${COMFY_PARITY_UMASK-}" ]; then
  umask "$COMFY_PARITY_UMASK"
  unset COMFY_PARITY_UMASK
fi
if [ -z "${COMFY_PARITY_SCENE-}" ]; then
  exec "$@"
fi
# In Git Bash `pwd -W` gives a directory as Windows programs read it.
case_dir=$(pwd -W 2> /dev/null || pwd)
here=$(cd "$(dirname "$0")" && (pwd -W 2> /dev/null || pwd))
: "${COMFY_PARITY_DIR:?a scene needs COMFY_PARITY_DIR}"
mkdir -p "$COMFY_PARITY_DIR"
cd "$COMFY_PARITY_DIR"
exec bun "$here/stand-in.mjs" "$case_dir" "$@"
