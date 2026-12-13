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
#
# COMFY_PARITY_CWD=<dir> runs it in that directory (made first) instead of
# the case's own.
#
# COMFY_PARITY_INSTALL=<dir> puts a copy of the package there (dist/cli.js
# and package.json), as an install would, and runs that: `bun <dir>/dist/cli.js`
# for the TypeScript, and the binary with COMFY_AI_PACKAGE_ROOT=<dir>. The
# copy is of the package the command was given: this checkout, or in the
# --handback run the runner's stand-in, whose entry only says it was
# reached. yargs's --version and its translations go by where dist/cli.js
# lies.
set -eu
if [ -n "${COMFY_PARITY_UMASK-}" ]; then
  umask "$COMFY_PARITY_UMASK"
  unset COMFY_PARITY_UMASK
fi
if [ -n "${COMFY_PARITY_INSTALL-}" ]; then
  case "$1 ${2-}" in
    "bun "*dist/cli.js) source=$(dirname "$(dirname "$2")") ;;
    *) source=${COMFY_AI_PACKAGE_ROOT:?COMFY_PARITY_INSTALL needs COMFY_AI_PACKAGE_ROOT for the binary} ;;
  esac
  mkdir -p "$COMFY_PARITY_INSTALL/dist"
  cp "$source/dist/cli.js" "$COMFY_PARITY_INSTALL/dist/cli.js"
  cp "$source/package.json" "$COMFY_PARITY_INSTALL/package.json"
  case "$1 ${2-}" in
    "bun "*dist/cli.js)
      shift 2
      set -- bun "$COMFY_PARITY_INSTALL/dist/cli.js" "$@"
      ;;
    *)
      COMFY_AI_PACKAGE_ROOT=$COMFY_PARITY_INSTALL
      export COMFY_AI_PACKAGE_ROOT
      ;;
  esac
  unset COMFY_PARITY_INSTALL
fi
if [ -n "${COMFY_PARITY_CWD-}" ]; then
  mkdir -p "$COMFY_PARITY_CWD"
  cd "$COMFY_PARITY_CWD"
  unset COMFY_PARITY_CWD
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
