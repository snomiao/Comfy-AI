#!/bin/sh
# Every proof that the binary behaves like the TypeScript npm publishes
# (dist/cli.js under bun), in one go, on Linux, macOS or Windows (in Git
# Bash there):
#
#   sh rs/parity/proof.sh <rustify's templates/parity/parity.mjs> <the comfy-ai binary>
#
# from the repository root, after `bun install` and `bun run build:cli`
# (dist/cli.js is both the TypeScript side and what the binary hands back
# to). The CI workflow's parity job runs this on each platform of
# `parity-platforms`, against the binary it has just built for that
# platform ($RUSTIFY_PLATFORM names it; without it, `uname` does).
#
# First rs/parity.json is checked to be what rs/parity.gen.mjs writes, and
# rs/src/help.rs to hold the help texts dist/cli.js prints. Then
# the cases are split into lanes (rs/parity/lanes.mjs), run side by side,
# each into a log of its own, every lane three times:
#
#   1. TypeScript against the binary, through rs/parity/run.sh, which puts
#      the stand-in daemon and tabs in front of a case that talks to one
#      (COMFY_AI_PACKAGE_ROOT lets the binary hand back to this checkout);
#   2. the binary alone against a stand-in package, which fails unless
#      exactly the cases marked "handback" for this system reach the
#      JavaScript;
#   3. on Linux and macOS, 1 again with standard output and standard error
#      a terminal (--tty stdout,stderr): bun colours console.error there.
#
# As many lanes as the machine has processors, at most 8 (PARITY_LANES says
# otherwise; Windows runners start few processes at once, so 3 there). On
# macOS and Windows, `cargo test` runs beside them (Linux has a job of its
# own for it). At the end one line is printed for each run that passed, and
# all of what a failed one wrote. The exit code is 0 only when all passed.
set -u
usage="usage: proof.sh <parity.mjs> <binary>"
# In Git Bash `pwd -W` gives a directory as Windows programs (node, the
# binary) read it.
here=$(pwd -W 2> /dev/null || pwd)
absolute() {
  case "$1" in
    /* | [A-Za-z]:[\\/]*) printf '%s\n' "$1" ;;
    *) printf '%s/%s\n' "$here" "$1" ;;
  esac
}
runner=$(absolute "${1:?$usage}")
binary=$(absolute "${2:?$usage}")
if command -v cygpath > /dev/null 2>&1; then
  runner=$(cygpath -m "$runner")
  binary=$(cygpath -m "$binary")
fi
cd "$(dirname "$0")/../.." || exit 1
root=$(pwd -W 2> /dev/null || pwd)

platform=${RUSTIFY_PLATFORM:-}
if [ -z "$platform" ]; then
  case "$(uname -s)" in
    Linux) platform=linux ;;
    Darwin) platform=darwin ;;
    MINGW* | MSYS* | CYGWIN*) platform=win32 ;;
    *) platform=$(uname -s) ;;
  esac
fi
processors=$(getconf _NPROCESSORS_ONLN 2> /dev/null || echo "${NUMBER_OF_PROCESSORS:-2}")
case "$platform" in
  win32*) lanes=${PARITY_LANES:-3} tty=no unit=yes ;;
  darwin*) lanes=${PARITY_LANES:-$processors} tty=yes unit=yes ;;
  *) lanes=${PARITY_LANES:-$processors} tty=yes unit=no ;;
esac
[ "$lanes" -gt 8 ] && lanes=8

node rs/parity.gen.mjs --check || exit 1
[ -f dist/cli.js ] || {
  echo "dist/cli.js is missing: run bun run build:cli first"
  exit 1
}
# The help texts the binary prints are yargs's, as dist/cli.js prints them.
node rs/help.gen.mjs --check || exit 1

# In $TMPDIR, which macOS's mktemp passes over without a template.
logs=$(mktemp -d "${TMPDIR:-/tmp}/comfy-ai-proof.XXXXXX") || exit 1
logs_for_node=$(cygpath -m "$logs" 2> /dev/null || printf '%s' "$logs")
node rs/parity/lanes.mjs rs/parity.json "$lanes" "$logs_for_node" || exit 1

start() {
  name=$1
  shift
  (
    "$@" > "$logs/$name.log" 2>&1
    echo $? > "$logs/$name.exit"
  ) &
}
lane() {
  cases=$logs_for_node/lane-$1.json
  code=0
  echo "== TypeScript against the binary"
  node "$runner" --cases "$cases" --ts "sh rs/parity/run.sh bun dist/cli.js" --rs "env COMFY_AI_PACKAGE_ROOT=$root sh rs/parity/run.sh $binary" || code=1
  echo "== which cases the binary hands back"
  node "$runner" --cases "$cases" --rs "sh rs/parity/run.sh $binary" --handback COMFY_AI_PACKAGE_ROOT=dist/cli.js || code=1
  if [ "$tty" = yes ]; then
    echo "== TypeScript against the binary, standard output and error a terminal"
    node "$runner" --cases "$cases" --tty stdout,stderr --ts "sh rs/parity/run.sh bun dist/cli.js" --rs "env COMFY_AI_PACKAGE_ROOT=$root sh rs/parity/run.sh $binary" || code=1
  fi
  return $code
}
runs=""
n=0
while [ "$n" -lt "$lanes" ]; do
  start "lane$n" lane "$n"
  runs="$runs lane$n"
  n=$((n + 1))
done
if [ "$unit" = yes ]; then
  start unit cargo test --release --locked --manifest-path rs/Cargo.toml
  runs="$runs unit"
fi
wait

echo "proof on $platform with bun $(bun --version), $lanes lane(s):$runs"
failed=0
same=0 native=0 back=0
for name in $runs; do
  code=$(cat "$logs/$name.exit" 2> /dev/null || echo "no exit code")
  if [ "$code" != 0 ]; then
    echo "$name: FAILED ($code)"
    cat "$logs/$name.log"
    failed=1
    continue
  fi
  case $name in
    lane*)
      count=$(sed -n 's/^all \([0-9]*\) case(s) behave the same$/\1/p' "$logs/$name.log" | head -n 1)
      same=$((same + ${count:-0}))
      count=$(sed -n 's/^\([0-9]*\) case(s) answered by the binary, .*/\1/p' "$logs/$name.log")
      native=$((native + ${count:-0}))
      count=$(sed -n 's/^.* answered by the binary, \([0-9]*\) handed back .*/\1/p' "$logs/$name.log")
      back=$((back + ${count:-0}))
      ;;
    unit) grep '^test result' "$logs/$name.log" | sed "s/^/$name: /" ;;
  esac
done
if [ "$failed" = 0 ]; then
  echo "parity: all $same case(s) behave the same; $native answered by the binary, $back handed back to the JavaScript, as the cases say"
  [ "$tty" = yes ] && echo "parity on a terminal (stdout and stderr): every case behaves the same"
  [ "$tty" = yes ] || echo "parity on a terminal: not here (no pseudo-terminal on Windows)"
  [ "$unit" = yes ] || echo "unit: not here (the workflow's cargo test job runs it on Linux)"
  # Each run of each lane names the cases skipped here, and why: the
  # reasons, summed over the lanes (every run of a lane skips the same).
  runs_per_lane=2
  [ "$tty" = yes ] && runs_per_lane=3
  tab=$(printf '\t')
  cat "$logs"/lane*.log | sed -n "s/^ *\([0-9][0-9]*\)  \(.*\)\$/\1$tab\2/p" | sort -t "$tab" -k 2 | awk -F "$tab" '
    $2 != reason { if (reason != "") print total "\t" reason; reason = $2; total = 0 }
    { total += $1 }
    END { if (reason != "") print total "\t" reason }' | while IFS="$tab" read -r total reason; do
    echo "  skipped on $platform: $((total / runs_per_lane))  $reason"
  done
fi
rm -rf "$logs"
exit $failed
