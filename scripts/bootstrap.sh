#!/usr/bin/env bash
# SYLA/0 bootstrap driver.
#
# Builds and verifies the self-hosting compiler chain:
#   Stage 0 : the Rust SYLA compiler (`syla`)
#   Stage 1 : Stage 0 compiles selfhost/syla0/compiler.syla to a native binary
#   Stage 2 : Stage 1 compiles its own source to C99; a host C compiler builds it
#   Stage 3 : Stage 2 compiles its own source again (repeatability check)
#
# Commands:
#   stage0 | stage1 | stage2 | stage3 | all
#   conformance [stage1|stage2|stage3]
#   compare
#   hashes
#   bench
#   info
#   clean
#
# Environment:
#   SYLA_CC          host C compiler command (e.g. clang, gcc, /path/to/cl.exe)
#   SYLA_HOST_SYLA   path to the Stage 0 `syla` executable
#
# Every generated artifact lives under build/bootstrap/ (project-owned).
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC="$ROOT/selfhost/syla0/compiler.syla"
RT_C="$ROOT/selfhost/syla0/rt.c"
RT_H="$ROOT/selfhost/syla0/rt.h"
CORPUS="$ROOT/selfhost/syla0/corpus"
OUT="$ROOT/build/bootstrap"
OBJ="$OUT/obj"
RECORDS="$ROOT/docs/reviews"

EXE=""
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) EXE=".exe" ;;
esac

die() { echo "bootstrap: $*" >&2; exit 1; }
say() { echo "bootstrap: $*"; }

to_win() {
  if command -v cygpath >/dev/null 2>&1; then cygpath -w "$1"; else printf '%s' "$1"; fi
}

sha() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

size_of() {
  if [ -f "$1" ]; then wc -c < "$1" | tr -d ' '; else echo 0; fi
}

now_ms() {
  if command -v python >/dev/null 2>&1; then
    python -c 'import time;print(int(time.time()*1000))'
  elif command -v python3 >/dev/null 2>&1; then
    python3 -c 'import time;print(int(time.time()*1000))'
  else
    date +%s000
  fi
}

# ---------------------------------------------------------------- toolchain

find_vcvars() {
  local vswhere="/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe"
  [ -x "$vswhere" ] || return 1
  local root
  root="$("$vswhere" -latest -products '*' -property installationPath 2>/dev/null | tr -d '\r')"
  [ -n "$root" ] || return 1
  local vcvars
  vcvars="$(to_win "$root")/VC/Auxiliary/Build/vcvars64.bat"
  [ -f "$(printf '%s' "$vcvars" | sed 's|\\|/|g; s|^\([A-Za-z]\):|/\L\1|')" ] || return 1
  printf '%s' "$vcvars"
}

CC_KIND=""      # "posix" | "msvc"
CC_CMD=""
VCVARS=""

detect_cc() {
  if [ -n "${SYLA_CC:-}" ]; then
    case "$SYLA_CC" in
      *cl.exe|*cl) CC_KIND="msvc" ;;
      *) CC_KIND="posix" ;;
    esac
    CC_CMD="$SYLA_CC"
    if [ "$CC_KIND" = "msvc" ]; then VCVARS="$(find_vcvars || true)"; fi
    return 0
  fi
  local c
  for c in cc gcc clang; do
    if command -v "$c" >/dev/null 2>&1; then
      CC_KIND="posix"
      CC_CMD="$c"
      return 0
    fi
  done
  VCVARS="$(find_vcvars || true)"
  if [ -n "$VCVARS" ]; then
    CC_KIND="msvc"
    CC_CMD="cl.exe"
    return 0
  fi
  return 1
}

cc_build() {
  # cc_build <output> <source...>
  # Uses a unique per-invocation object directory under $OUT/obj so concurrent
  # verification runs cannot lock or overwrite shared rt.obj artifacts.
  local out="$1"; shift
  local base_tag
  base_tag="$(basename "$out" | tr -c 'A-Za-z0-9._-' '_')"
  local run_obj="$OBJ/${base_tag}_$$_$(date +%N 2>/dev/null || echo 0)"
  mkdir -p "$run_obj" "$(dirname "$out")"
  if [ "$CC_KIND" = "posix" ]; then
    "$CC_CMD" -O2 -std=c99 -I "$ROOT/selfhost/syla0" -o "$out" "$@"
    local rc=$?
    rm -rf "$run_obj"
    return $rc
  fi
  local bat="$run_obj/_cc.bat"
  {
    echo '@echo off'
    [ -n "$VCVARS" ] && echo "call \"$VCVARS\" >nul 2>&1"
    printf 'cl /nologo /W3 /O2 /I "%s" /Fo:"%s\\\\" /Fe:"%s"' \
      "$(to_win "$ROOT/selfhost/syla0")" "$(to_win "$run_obj")" "$(to_win "$out")"
    local s
    for s in "$@"; do printf ' "%s"' "$(to_win "$s")"; done
    echo ''
    echo 'exit /b %ERRORLEVEL%'
  } > "$bat"
  cmd //c "$(to_win "$bat")"
  local rc=$?
  rm -rf "$run_obj"
  return $rc
}

need_stage0() {
  local syla="${SYLA_HOST_SYLA:-$ROOT/target/release/syla$EXE}"
  if [ ! -x "$syla" ]; then
    say "building Stage 0 (cargo build --release --bin syla)"
    ( cd "$ROOT" && cargo build --release --locked --bin syla ) || die "Stage 0 build failed"
  fi
  [ -x "$syla" ] || die "Stage 0 compiler not found at $syla"
  printf '%s' "$syla"
}

# ---------------------------------------------------------------- stages

stage0() {
  local syla
  syla="$(need_stage0)"
  mkdir -p "$OUT"
  say "Stage 0: $("$syla" version 2>/dev/null | head -1)"
  say "stage0 ok ($syla)"
  printf '%s' "$syla" > "$OUT/stage0.path"
}

stage1() {
  local syla
  syla="$(cat "$OUT/stage0.path" 2>/dev/null || need_stage0)"
  mkdir -p "$OUT"
  local t0 t1
  t0="$(now_ms)"
  "$syla" build "$SRC" --target native -o "$OUT/stage1$EXE" || die "Stage 0 -> Stage 1 compilation failed"
  t1="$(now_ms)"
  [ -x "$OUT/stage1$EXE" ] || die "Stage 1 executable missing"
  echo -e "stage1\t$((t1 - t0))\t$(size_of "$OUT/stage1$EXE")\t$(sha "$OUT/stage1$EXE")" > "$OUT/stage1.meta"
  say "stage1 built in $((t1 - t0)) ms, $(size_of "$OUT/stage1$EXE") bytes"
}

stage2() {
  [ -x "$OUT/stage1$EXE" ] || die "stage1 missing; run: $0 stage1"
  local t0 t1
  t0="$(now_ms)"
  ( cd "$ROOT" && "$OUT/stage1$EXE" "$SRC" > "$OUT/stage2.c" ) || die "Stage 1 failed to compile its own source"
  t1="$(now_ms)"
  local tc0 tc1
  tc0="$(now_ms)"
  cc_build "$OUT/stage2$EXE" "$OUT/stage2.c" "$RT_C" || die "host C compiler rejected stage2.c"
  tc1="$(now_ms)"
  [ -x "$OUT/stage2$EXE" ] || die "Stage 2 executable missing"
  echo -e "stage2\t$((t1 - t0))\t$(size_of "$OUT/stage2.c")\t$(sha "$OUT/stage2.c")\tcc_ms=$((tc1 - tc0))\t$(sha "$OUT/stage2$EXE")" > "$OUT/stage2.meta"
  say "stage2 built (compiler $((t1 - t0)) ms, cc $((tc1 - tc0)) ms, C $(size_of "$OUT/stage2.c") bytes)"
}

stage3() {
  [ -x "$OUT/stage2$EXE" ] || die "stage2 missing; run: $0 stage2"
  local t0 t1
  t0="$(now_ms)"
  ( cd "$ROOT" && "$OUT/stage2$EXE" "$SRC" > "$OUT/stage3.c" ) || die "Stage 2 failed to compile its own source"
  t1="$(now_ms)"
  cc_build "$OUT/stage3$EXE" "$OUT/stage3.c" "$RT_C" || die "host C compiler rejected stage3.c"
  [ -x "$OUT/stage3$EXE" ] || die "Stage 3 executable missing"
  echo -e "stage3\t$((t1 - t0))\t$(size_of "$OUT/stage3.c")\t$(sha "$OUT/stage3.c")\t$(sha "$OUT/stage3$EXE")" > "$OUT/stage3.meta"
  say "stage3 built (compiler $((t1 - t0)) ms, C $(size_of "$OUT/stage3.c") bytes)"
}

compare() {
  [ -f "$OUT/stage2.c" ] && [ -f "$OUT/stage3.c" ] || die "stage2/stage3 output missing"
  local h2 h3
  h2="$(sha "$OUT/stage2.c")"
  h3="$(sha "$OUT/stage3.c")"
  if [ "$h2" = "$h3" ]; then
    say "REPEATABLE: stage2.c == stage3.c ($h2)"
    return 0
  fi
  say "DIFFERENT: stage2.c=$h2 stage3.c=$h3"
  return 1
}

# ---------------------------------------------------------------- conformance

conformance() {
  local stage="${1:-stage2}"
  local exe="$OUT/$stage$EXE"
  [ -x "$exe" ] || die "$stage missing"
  [ -d "$CORPUS" ] || die "corpus directory missing"
  local pass=0 fail=0 total=0
  local results="$OUT/conformance-$stage.tsv"
  echo -e "case\tstatus\texpected\texit" > "$results"
  local f base expected want_code
  for f in "$CORPUS"/*.syla; do
    [ -f "$f" ] || continue
    base="$(basename "$f" .syla)"
    total=$((total + 1))
    local c="$OUT/corpus/$base.c"
    local bin="$OUT/corpus/$base$EXE"
    local diag="$OUT/corpus/$base.diag"
    mkdir -p "$OUT/corpus"
    local compiled=0
    if ( cd "$ROOT" && "$exe" "$f" > "$c" 2> "$diag" ); then compiled=1; fi
    if [ -f "$CORPUS/$base.errors" ]; then
      # Must be rejected with every expected diagnostic code present.
      if [ "$compiled" -eq 1 ]; then
        fail=$((fail + 1)); echo -e "$base\tFAIL(accepted)\t-\t0" >> "$results"
        say "  expected rejection but the compiler accepted: $base"
        continue
      fi
      local ok=1 want
      while IFS= read -r want; do
        [ -z "$want" ] && continue
        if ! grep -qF -- "$want" "$c" && ! grep -qF -- "$want" "$diag"; then ok=0; fi
      done < "$CORPUS/$base.errors"
      if [ "$ok" -eq 1 ]; then
        pass=$((pass + 1)); echo -e "$base\tPASS(reject)\t-\t1" >> "$results"
      else
        fail=$((fail + 1)); echo -e "$base\tFAIL(diagnostic)\t-\t1" >> "$results"
        say "  diagnostic mismatch: $base"
      fi
      continue
    fi
    if [ "$compiled" -eq 0 ]; then
      fail=$((fail + 1)); echo -e "$base\tFAIL(compile)\t-\t1" >> "$results"
      say "  compiler rejected valid program: $base"
      head -3 "$c" >&2
      continue
    fi
    if cc_build "$bin" "$c" "$RT_C" > "$OUT/corpus/$base.cc.log" 2>&1; then
      local got="$OUT/corpus/$base.out"
      "$bin" > "$got" 2>&1
      local code=$?
      if [ -f "$CORPUS/$base.expected" ]; then
        if diff -q "$CORPUS/$base.expected" "$got" >/dev/null 2>&1; then
          pass=$((pass + 1)); echo -e "$base\tPASS\t-\t$code" >> "$results"
        else
          fail=$((fail + 1)); echo -e "$base\tFAIL(output)\t-\t$code" >> "$results"
          say "  output mismatch: $base"
        fi
      else
        pass=$((pass + 1)); echo -e "$base\tPASS(no-expectation)\t-\t$code" >> "$results"
      fi
    else
      fail=$((fail + 1)); echo -e "$base\tFAIL(cc)\t-\t1" >> "$results"
      say "  host C compiler failed on $base (see $OUT/corpus/$base.cc.log)"
    fi
  done
  say "$stage conformance: $pass passed, $fail failed, $total total"
  [ "$fail" -eq 0 ] || return 1
}

# ---------------------------------------------------------------- reporting

hashes() {
  local f
  for f in "$OUT/stage1$EXE" "$OUT/stage2.c" "$OUT/stage2$EXE" "$OUT/stage3.c" "$OUT/stage3$EXE"; do
    [ -f "$f" ] && printf '%s\t%s\t%s\n' "$(basename "$f")" "$(size_of "$f")" "$(sha "$f")"
  done
}

bench() {
  [ -x "$OUT/stage2$EXE" ] || die "stage2 missing"
  local tsv="$OUT/bench.tsv"
  echo -e "metric\tvalue_ms" > "$tsv"
  local input="$CORPUS/compiler_shaped.syla"
  [ -f "$input" ] || input="$SRC"
  local runs=3 i t0 t1
  for i in 1 2 3; do
    t0="$(now_ms)"; ( cd "$ROOT" && "$OUT/stage2$EXE" "$input" > /dev/null ); t1="$(now_ms)"
    echo -e "stage2_compile_run$i\t$((t1 - t0))" >> "$tsv"
  done
  t0="$(now_ms)"; ( cd "$ROOT" && "$OUT/stage2$EXE" "$SRC" > /dev/null ); t1="$(now_ms)"
  echo -e "stage2_selfcompile\t$((t1 - t0))" >> "$tsv"
  t0="$(now_ms)"; ( cd "$ROOT" && "$OUT/stage3$EXE" "$SRC" > /dev/null ); t1="$(now_ms)"
  echo -e "stage3_selfcompile\t$((t1 - t0))" >> "$tsv"
  cat "$tsv"
}

info() {
  say "root:   $ROOT"
  say "source: $SRC ($(wc -l < "$SRC" | tr -d ' ') lines)"
  say "corpus: $CORPUS"
  say "build:  $OUT"
  if detect_cc; then
    say "host C compiler: $CC_KIND ($CC_CMD)"
  else
    say "host C compiler: NOT FOUND (set SYLA_CC)"
  fi
  [ -f "$OUT/stage1.meta" ] && say "stage1: $(cat "$OUT/stage1.meta")"
  [ -f "$OUT/stage2.meta" ] && say "stage2: $(cat "$OUT/stage2.meta")"
  [ -f "$OUT/stage3.meta" ] && say "stage3: $(cat "$OUT/stage3.meta")"
}

clean() {
  case "$OUT" in
    "$ROOT"/build/bootstrap) rm -rf "$OUT"; say "removed $OUT" ;;
    *) die "refusing to remove $OUT" ;;
  esac
}

# ---------------------------------------------------------------- main

detect_cc || say "warning: no host C compiler detected (Stage 2/3 and conformance need one)"

cmd="${1:-all}"
case "$cmd" in
  stage0) stage0 ;;
  stage1) stage0; stage1 ;;
  stage2) stage1; stage2 ;;
  stage3) stage2; stage3 ;;
  all) stage0; stage1; stage2; stage3; compare ;;
  conformance) conformance "${2:-stage2}" ;;
  compare) compare ;;
  hashes) hashes ;;
  bench) bench ;;
  info) info ;;
  clean) clean ;;
  *) die "unknown command '$cmd'" ;;
esac
