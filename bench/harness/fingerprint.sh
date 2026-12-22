#!/usr/bin/env bash
# Emit the environment fingerprint as JSON on stdout. A number without its
# environment is not a result — every provider result embeds this object.
#   usage: fingerprint.sh <sut-dir> [database-json]
# The second argument is the database the run read, `null` where it read none.
set -euo pipefail

# From where the SUT was built: one of another commit pins its own toolchain and
# resolves its own versions, never this tree's.
cd "${1:?usage: fingerprint.sh <sut-dir> [database-json]}"

# "model name" is x86-only; on aarch64 fall back to lscpu vendor + arch.
cpu_model=$(awk -F': ' '/model name/{print $2; exit}' /proc/cpuinfo 2>/dev/null)
if [ -z "$cpu_model" ] || [ "$cpu_model" = "-" ]; then
  vendor=$(lscpu 2>/dev/null | awk -F': +' '/^Vendor ID/{print $2; exit}')
  cpu_model="${vendor:-unknown} $(uname -m)"
fi

# These reads stand alone in an assignment: `set -e` does not see one that fails
# inside another command's arguments.
host=$(hostname -s)
# What the binary links, as cargo says it: a Cargo.lock also names crates that
# no feature of the build turns on.
linked=""
[ ! -f Cargo.toml ] || linked=$(cargo tree --locked --edges normal --prefix none)
crate_version() { # crate_version <crate> — the one the SUT links, empty where it links none
  awk -v crate="$1" '$1 == crate && !n++ {print substr($2, 2)}' <<<"$linked"
}
locked=""
[ ! -f package-lock.json ] || locked=$(jq -ce '.packages | objects' package-lock.json) \
  || { echo "FAIL fingerprint — $PWD/package-lock.json names no packages" >&2; exit 1; }
npm_version() { # npm_version <package> — the one `npm ci` installs, empty where it installs none
  jq -r --arg key "node_modules/$1" '.[$key].version // ""' <<<"$locked"
}

# `node` runs in a session of its own: it takes Ctrl-Z whatever it was started ignoring,
# and stopped it would hold the run.
jq -n \
  --arg date "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --arg host "$host" \
  --arg cpu "$cpu_model" \
  --argjson cores "$(nproc)" \
  --arg kernel "$(uname -r)" \
  --arg rustc "$(rustc --version 2>/dev/null || echo absent)" \
  --arg node "$(setsid node --version 2>/dev/null || echo absent)" \
  --arg oha "$(oha --version 2>/dev/null || echo absent)" \
  --arg nestrs "$(crate_version nest-rs)" \
  --arg sea_orm "$(crate_version sea-orm)" \
  --arg laravel_rust "$(crate_version laravel-rust)" \
  --arg nestjs "$(npm_version @nestjs/core)" \
  --arg drizzle_orm "$(npm_version drizzle-orm)" \
  --arg pg "$(npm_version pg)" \
  --argjson database "${2:-null}" \
  '{date: $date, host: $host, cpu: $cpu, cores: $cores, kernel: $kernel,
    toolchain: {rustc: $rustc, node: $node, oha: $oha},
    versions: ({nestrs: $nestrs, sea_orm: $sea_orm, laravel_rust: $laravel_rust, nestjs: $nestjs, drizzle_orm: $drizzle_orm, pg: $pg}
      | with_entries(select(.value != ""))),
    database: $database}'
