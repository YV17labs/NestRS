#!/usr/bin/env bash
# Process-mode bench runner — builds ONE SUT, makes the database its
# provider.toml names, gates it on the contract, then measures every tier with
# oha and writes <results-dir>/<provider>.json.
#
#   usage: run.sh <sut-dir> [results-dir]
#
# Protocol per tier: warmup (thrown away) → BENCH_RUNS measured runs → medians,
# and the SUT's RSS once the tier's last run ends. One request of a measured run
# refused, dropped or left hanging ends the script, as a load cut short or a
# database server that stops answering does, and no result is written.
# A result takes its name once whole, in place of the provider's earlier one: a
# run that ends before that, by a signal too, leaves every file of <results-dir> as
# it was.
# One run at a time on a machine: a second one is refused before its build.
# Ctrl-Z suspends nothing from the first boot on: start the run with `&` to keep the
# terminal.
# The SUT is pinned to BENCH_SUT_CPUS, the load generator to BENCH_LOAD_CPUS —
# they never share a core. Two regimes are published: per-core (SUT pinned to
# one core — apples-to-apples efficiency) and all-cores (BENCH_SUT_CPUS=all —
# scaling; needs a host with enough cores to also isolate the load generator).
# Tunables (defaults are the quick local protocol; published runs use
# BENCH_WARMUP=30 BENCH_RUNS=5 BENCH_DURATION=30):
#   BENCH_WARMUP=10 BENCH_DURATION=15        (whole seconds)
#   BENCH_RUNS=3 BENCH_CONNECTIONS=64        (whole numbers)
#   BENCH_SUT_CPUS=0 BENCH_LOAD_CPUS=1-3     ("all" = no pinning)
#   BENCH_LABEL=base                         (the result's label, in its name
#                                             and its report row, to keep two
#                                             commits of one provider apart)
#   BENCH_TIERS=t0,t1                        (those tiers alone, and no variant
#                                             this run does not ask for: a
#                                             commit that predates a tier)
#   BENCH_EXPORTED_ENV="K=V K=V"             (the exported variant's environment
#                                             for this run, over the manifest's;
#                                             set, it is asked for under
#                                             BENCH_TIERS too, which then names
#                                             t1, the tier it measures)
#   GATE_ONLY=1                              (stops after the gate: nothing is
#                                             measured, no result is written)
#
# The database a run reads is set here and nowhere else, alike for every
# provider (CONTRACT.md, "The database"): a provider.toml names the variables
# its framework reads (`database_url_var`, `database_pool_var`), never a value.
#   BENCH_DB_SERVER=postgres://nestrs:nestrs@postgres:5432
#                                            (the server alone, its role a
#                                             superuser: the run makes the
#                                             database `bench` there, refuses
#                                             one already there, drops its own)
#   BENCH_DB_CA=/usr/local/share/ca-certificates/nestrs-development.crt
#                                            (the authority every client
#                                             verifies its certificate against)
#   BENCH_DB_POOL=10                         (the most connections a SUT holds)
#   BENCH_DB_CPUS=all                        (the cores the server runs on, read
#                                             from it and refused where they
#                                             differ; "all" compares nothing)
#
# Beside the contract's tiers, a provider measures the variants its
# provider.toml declares (CONTRACT.md, "Variants"), each in a boot of its own:
#   h2c = "true"               t1 over HTTP/2 with prior knowledge
#   quiet_env = "K=V"          t1 with the SUT's per-request line off
#   compressed_env = "K=V"     t5 with `Accept-Encoding: gzip, br`, compression on
#   exported_env = "K=V"       t1 exporting over OTLP to the collector this
#                              script runs (`otelcol` on PATH, 4318 and 8888
#                              free) on the load's cores
set -euo pipefail

BENCH_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PROVIDER_DIR="$(cd "${1:?usage: run.sh <sut-dir> [results-dir]}" && pwd)"
RESULTS_DIR="${2:-$BENCH_DIR/results/$(date +%Y-%m-%d)-$(hostname -s)}"

WARMUP="${BENCH_WARMUP:-10}"
RUNS="${BENCH_RUNS:-3}"
DURATION="${BENCH_DURATION:-15}"
CONNECTIONS="${BENCH_CONNECTIONS:-64}"
SUT_CPUS="${BENCH_SUT_CPUS:-0}"
LOAD_CPUS="${BENCH_LOAD_CPUS:-1-3}"
DB_SERVER="${BENCH_DB_SERVER:-postgres://nestrs:nestrs@postgres:5432}"
DB_CA="${BENCH_DB_CA:-/usr/local/share/ca-certificates/nestrs-development.crt}"
DB_POOL="${BENCH_DB_POOL:-10}"
DB_CPUS="${BENCH_DB_CPUS:-all}"
# Digits alone: `load` writes the unit after them, so `1m` would be measured as
# `1ms`, and refused only by the result's JSON, once everything is measured.
whole_number='^[1-9][0-9]*$'
for setting in WARMUP RUNS DURATION CONNECTIONS DB_POOL; do
  [[ ${!setting} =~ $whole_number ]] \
    || { echo "FAIL BENCH_$setting — write a whole number, 1 or more, with no unit: a warmup and a duration are in seconds"; exit 1; }
done
# Not tunables: the run's own database, and the one way any client here reaches
# the server, its certificate and its name verified.
DB_NAME=bench
DB_TLS="sslmode=verify-full&sslrootcert=$DB_CA"
# The host by name or address: libpq reads an empty one, or a `%2F`, as a Unix
# socket, over which it ignores `sslmode`.
server_alone='^postgres(ql)?://([^/?#@[:space:]]+@)?[^/?#@%,:[:space:]][^/?#@%,[:space:]]*$'
[[ $DB_SERVER =~ $server_alone ]] \
  || { echo "FAIL BENCH_DB_SERVER — write the server alone, postgres://<role>:<password>@<host>:<port>"; exit 1; }
# It goes as it is into the URL's query, where a `&` would open a second
# `sslmode`, the one read; and each client reads it from its own directory.
ca_path='^/[A-Za-z0-9._/-]+$'
[[ $DB_CA =~ $ca_path ]] \
  || { echo "FAIL BENCH_DB_CA — write an absolute path, of letters, digits, '.', '_', '-' and '/' alone"; exit 1; }
# Read as 0, `true` would measure, and replace the results already there.
[[ ${GATE_ONLY:-0} =~ ^[01]$ ]] \
  || { echo "FAIL GATE_ONLY — write 1 to stop after the gate, 0 to measure"; exit 1; }
source "$BENCH_DIR/contract/tiers.sh"

ECHO_BODY='{"message":"Hello World"}'
BEARER='Authorization: Bearer bench'
COMPRESSED='Accept-Encoding: gzip, br'
CHIRP=/chirps/01980000-0001-7000-8000-0000000000c8
# The seconds a process the run starts has to be up in, a request under load to be
# answered in, the database server to answer a statement, and a process told to stop
# to exit. No tunable: every result was held to the same bound.
ANSWER_WITHIN=30

manifest="$PROVIDER_DIR/provider.toml"
val() { sed -n "s/^$1 *= *\"\{0,1\}\([^\"]*\)\"\{0,1\}\$/\1/p" "$manifest" | head -1; }
name=$(val name); variant=$(val variant); runtime=$(val runtime); port=$(val port)
build_cmd=$(val build); start_cmd=$(val start)
h2c=$(val h2c); quiet_env=$(val quiet_env); compressed_env=$(val compressed_env)
exported_env=${BENCH_EXPORTED_ENV-$(val exported_env)}
if [ -n "${BENCH_TIERS:-}" ]; then
  h2c=""; quiet_env=""; compressed_env=""; exported_env=${BENCH_EXPORTED_ENV-}
fi
# Were its tier left out, the variant would be booted and never measured.
[ -z "$exported_env" ] || wanted t1 \
  || { echo "FAIL BENCH_EXPORTED_ENV — its variant measures t1: name t1 in BENCH_TIERS too"; exit 1; }
migrate_cmd=$(val migrate)
database_url_var=$(val database_url_var); database_pool_var=$(val database_pool_var)
# What the SUT and its migrations are told of the database: nothing for a
# provider naming none, as at a commit that predates the database tiers.
database_env=()
if [ -n "$migrate_cmd$database_url_var$database_pool_var" ]; then
  if [ -z "$migrate_cmd" ] || [ -z "$database_url_var" ] || [ -z "$database_pool_var" ]; then
    echo "FAIL $manifest — a provider reading a database names migrate, database_url_var and database_pool_var"
    exit 1
  fi
  database_env=("$database_url_var=$DB_SERVER/$DB_NAME?$DB_TLS" "$database_pool_var=$DB_POOL")
fi
# Whether this run covers a tier that reads the database, which is then the
# run's own: over one it did not make, the result would say nothing of it.
reads_database=""
if wanted t6 || wanted t7; then
  reads_database=1
  [ ${#database_env[@]} -gt 0 ] \
    || { echo "FAIL t6, t7 — $manifest names no database for them to read; name the tiers it serves in BENCH_TIERS"; exit 1; }
fi
database=null
id="$name-$variant${BENCH_LABEL:+-$BENCH_LABEL}"
result="$RESULTS_DIR/$id.json"
base="http://127.0.0.1:$port"

# pin <cpuset> <cmd...> — the command in place of the subshell calling it, so `$!` is the
# command, on those cores ("all": on any). The kernel kills it with this script, whose trap
# SIGKILL skips; a worker outliving both would hold the lock, descriptor 9.
pin() {
  local cpus="$1"; shift
  [ "$cpus" = "all" ] || set -- taskset -c "$cpus" "$@"
  exec setpriv --pdeathsig KILL "$@" 9>&-
}

# detach <cpuset> <cmd...> — `pin`, and a session of its own, where no signal of the terminal
# comes: Node takes one it was started ignoring.
detach() { pin "$1" setsid "${@:2}"; }

# sql <database> -c <statement> | -f <file> — what the run itself asks the server,
# rows unaligned; it never prompts, and is given up on past ANSWER_WITHIN. `timeout`
# runs psql in a process group of its own, which Ctrl-C does not reach: interrupted,
# psql may fail a statement the server carried out.
sql() {
  local status=0
  PGOPTIONS='-c client_min_messages=warning' timeout -k 5 "$ANSWER_WITHIN" \
    psql -X -w -q -A -t -v ON_ERROR_STOP=1 -d "$DB_SERVER/$1?$DB_TLS" "${@:2}" || status=$?
  case "$status" in
    124 | 137) echo "FAIL database — BENCH_DB_SERVER did not answer within ${ANSWER_WITHIN}s" >&2 ;;
  esac
  return "$status"
}

# end <pid> — SIGTERM, then SIGKILL past ANSWER_WITHIN, then SIGKILL to what it leaves of
# its process group, as an orchestrator does; returns its exit status.
end() {
  local deadline=$((SECONDS + ANSWER_WITHIN))
  kill "$1" 2>/dev/null || true
  while kill -0 "$1" 2>/dev/null; do
    [ "$SECONDS" -le "$deadline" ] || kill -KILL "$1" 2>/dev/null || true
    sleep 0.01
  done
  kill -KILL -- "-$1" 2>/dev/null || true
  wait "$1" 2>/dev/null
}

# fail_with <failure> <log> — ends the run on the last lines of what failed.
fail_with() { echo "$1 — $2:"; tail -20 "$2"; exit 1; }

# Two runs at once would share cores, and rebuild a binary the other has yet to boot.
# Refused before the cleanup is set, which would drop what the first one is writing.
exec 9>/tmp/nestrs-bench.lock
flock -n 9 || { echo "FAIL — another run is in progress on this machine: wait for its end"; exit 1; }

# What ends a run from outside: a closed terminal, Ctrl-C, Ctrl-\, and `kill` or
# `timeout`.
ENDING_SIGNALS=(HUP INT QUIT TERM)

tmp=""
pid="" collector=""
database_made=""
cleanup() {
  # From here nothing cuts it short or starts it over, what it runs included.
  trap '' "${ENDING_SIGNALS[@]}"
  local child
  # Off bash's own list, since a signal may part a start from the `pid=$!` after it, and by
  # name, since bash drops from that list one a signal killed, whose group may live on.
  for child in $(jobs -p) $pid $collector; do end "$child" || true; done
  rm -rf "$tmp" "$result.partial" || true
  if [ -n "$database_made" ]; then
    # On stderr: a signal under load finds stdout still on the load's own file.
    sql postgres -c "DROP DATABASE IF EXISTS $DB_NAME WITH (FORCE)" \
      || echo "the database $DB_NAME may still be on BENCH_DB_SERVER: drop it before the next run" >&2
  fi
}
trap cleanup EXIT
# oha takes Ctrl-C as the end of its load and exits 0, after which bash goes on but
# for a trap. Bash also waits for the command under way, a CREATE DATABASE included,
# only for a signal that has one. The script dies of it, so a loop around it ends too.
# The signal is sent by the `kill` program, in bash's place: bash itself ignores
# SIGQUIT once its trap is gone.
interrupt() { cleanup; trap - EXIT "$1"; exec kill -"$1" $$; }
for signal in "${ENDING_SIGNALS[@]}"; do
  # shellcheck disable=SC2064 # expanded now: each trap names its own signal
  trap "interrupt $signal" "$signal"
done
tmp="$(mktemp -d)"

# Where `start` and `migrate` read what `build` makes: a target directory the caller's
# environment or cargo's config names would leave them an earlier binary.
export CARGO_TARGET_DIR="$PROVIDER_DIR/target"
echo "=== $id — build"
(cd "$PROVIDER_DIR" && eval "$build_cmd") >"$tmp/build.log" 2>&1 9>&- \
  || fail_with "BUILD FAILED" "$tmp/build.log"

# ── The run's database: made here, its tables by the provider's migrations ───
if [ ${#database_env[@]} -gt 0 ]; then
  echo "=== $id — database"
  command -v psql >/dev/null || { echo "FAIL database — no psql on PATH (RUNBOOK.md, Prerequisites)"; exit 1; }
  server_cpus=$(sql postgres -c "SELECT (regexp_match(pg_read_file('/proc/self/status'), 'Cpus_allowed_list:\s+(\S+)'))[1]")
  [ "$DB_CPUS" = "all" ] || [ "$DB_CPUS" = "$server_cpus" ] \
    || { echo "FAIL database — the server runs on core(s) $server_cpus, BENCH_DB_CPUS says $DB_CPUS (RUNBOOK.md, The database)"; exit 1; }
  # Never dropped first: one already there is another run's, or a killed run's. The
  # answer is noted by the command that waits for it, so no signal parts the two.
  database_made=$(sql postgres -c "CREATE DATABASE $DB_NAME" -c '\echo made') \
    || { echo "FAIL database — BENCH_DB_SERVER did not say it made $DB_NAME; where it holds one, another run is using it, or a run killed or left unanswered made it (RUNBOOK.md, The database)"; exit 1; }
  (cd "$PROVIDER_DIR" && env "${database_env[@]}" sh -c "$migrate_cmd") >"$tmp/migrate.log" 2>&1 9>&- \
    || fail_with "MIGRATE FAILED" "$tmp/migrate.log"
fi

rss() { awk '/VmRSS/{print $2}' "/proc/$pid/status"; }

# holds <pid> <port> — whether that process itself listens on the port. An answer does not
# say so: on a port already taken, the one that holds it answers as the process dies.
holds() {
  local listening
  listening=$(ss -Hltnp "sport = :$2") || exit 1
  [[ $listening == *"pid=$1,"* ]]
}

# boot [env K=V...] — spawn the SUT pinned and wait for its own first 200 on /ping, given
# up on past ANSWER_WITHIN; sets `pid` and `booted_ms` (spawn → first 200).
boot() {
  local t0 deadline remaining
  t0=$(date +%s%N) deadline=$((SECONDS + ANSWER_WITHIN))
  (cd "$PROVIDER_DIR" && detach "$SUT_CPUS" env NODE_ENV=production "${database_env[@]}" "$@" sh -c "exec $start_cmd") >"$tmp/sut.log" 2>&1 &
  pid=$!
  booted_ms=""
  while remaining=$((deadline - SECONDS)) && [ "$remaining" -gt 0 ]; do
    # Given what remains, never 0, which curl reads as no bound: a stopped process still takes
    # the connection. The exit code beside the status: a 200 hung mid-body is still a 200.
    if [ "$(curl -s -m "$remaining" -o /dev/null -w '%{http_code} %{exitcode}' "$base/ping" 2>/dev/null)" = "200 0" ]; then
      booted_ms=$(( ($(date +%s%N) - t0) / 1000000 ))
      holds "$pid" "$port" && return
    fi
    kill -0 "$pid" 2>/dev/null || fail_with "SUT DIED" "$tmp/sut.log"
    sleep 0.01
  done
  fail_with "SUT never answered 200 on $base/ping within ${ANSWER_WITHIN}s, from the process \`start\` launches (a wrapper must exec its server)" "$tmp/sut.log"
}

# stop — end the SUT; sets `sut_exit`, its status, and empties `pid`, a number the kernel
# may now give another process.
stop() {
  sut_exit=0; end "$pid" || sut_exit=$?
  pid=""
  [ "$sut_exit" != 137 ] || echo "the SUT was killed: it had not exited ${ANSWER_WITHIN}s after SIGTERM"
}

# boot_collector — spawn the collector on the load's cores and wait until it listens on its
# two ports (otelcol.yaml), given up on past ANSWER_WITHIN; sets `collector`.
boot_collector() {
  local deadline=$((SECONDS + ANSWER_WITHIN))
  command -v otelcol >/dev/null \
    || { echo "FAIL t1-exported — no otelcol on PATH (RUNBOOK.md, Prerequisites)"; exit 1; }
  (detach "$LOAD_CPUS" otelcol --config "$BENCH_DIR/harness/otelcol.yaml") >"$tmp/otelcol.log" 2>&1 &
  collector=$!
  while [ "$SECONDS" -lt "$deadline" ]; do
    holds "$collector" 4318 && holds "$collector" 8888 && return
    kill -0 "$collector" 2>/dev/null || fail_with "COLLECTOR DIED" "$tmp/otelcol.log"
    sleep 0.01
  done
  fail_with "COLLECTOR never listened on 4318 and 8888 within ${ANSWER_WITHIN}s" "$tmp/otelcol.log"
}

# stop_collector — end the collector; empties `collector`, as `stop` does `pid`.
stop_collector() { end "$collector" || true; collector=""; }

# dropped <field> — the count the SDK's shutdown line carries on the SUT's
# console, where its exit ends: 0 where it filed none, as it files none for an
# empty count; null where the SUT did not exit cleanly, which says nothing.
dropped() {
  [ "$sut_exit" = 0 ] || { echo null; return; }
  tail -n 1000 "$tmp/sut.log" | grep -oE "\"?$1\"?[:=][0-9]+" | tail -1 | grep -oE '[0-9]+$' || echo 0
}

# load <seconds> <url> <json> [oha args...] — that long a load, as oha's JSON: `-w`
# and `-t` so every request sent is in it, the last waited for, a hung one given
# up on. Interrupted, oha exits 0 all the same: its own clock says it was whole.
load() {
  (pin "$LOAD_CPUS" oha -z "${1}s" -w -t "${ANSWER_WITHIN}s" -c "$CONNECTIONS" --no-tui --output-format json "${@:4}" "$2") >"$3"
  jq -e --argjson asked "$1" '.summary.total >= $asked' "$3" >/dev/null \
    || { echo "FAIL $2 — the load ended after $(jq .summary.total "$3")s of the ${1}s asked"; exit 1; }
}

measured=()
# measure_tier <tier> <path> [oha args...] — the tier's runs and its loaded RSS.
measure_tier() {
  local tier="$1" path="$2" i run
  shift 2
  wanted "$tier" || return 0
  echo "=== $id — $tier: warmup ${WARMUP}s + ${RUNS}×${DURATION}s @ ${CONNECTIONS} conns"
  load "$WARMUP" "$base$path" "$tmp/$tier-warmup.json" "$@"
  for i in $(seq 1 "$RUNS"); do
    run="$tmp/$tier-run$i.json"
    load "$DURATION" "$base$path" "$run" "$@"
    # A failure would read as speed: oha's rate counts a refusal and a reset, and
    # a request left hanging lowers the latency of the others.
    jq -e '(.statusCodeDistribution | keys) == ["200"] and .errorDistribution == {}' "$run" >/dev/null || {
      echo "FAIL $tier $path — under load, answered $(jq -c .statusCodeDistribution "$run"), unanswered $(jq -c .errorDistribution "$run") (want every request answered 200)"
      exit 1
    }
    sleep 1
  done
  rss >"$tmp/$tier.rss"
  measured+=("$tier")
}

# ── Cold start: spawn → first 200 on /ping ───────────────────────────────────
# From here Ctrl-Z suspends nothing, nor do the terminal's two other stops: a load
# stopped and resumed ends on time all the same, at a part of its rate, and a boot
# counts the pause. No sooner: npm, which a build runs, takes them whatever it was
# started ignoring, and would stay stopped under a script that goes on.
trap '' TSTP TTIN TTOU
echo "=== $id — cold start + boot"
boot
cold_ms="$booted_ms"
rss_idle=$(rss)

# ── Conformance gate — a non-conforming SUT is never measured ────────────────
echo "=== $id — conformance gate"
if [ -n "$reads_database" ]; then
  # Over empty tables first: an answer that is no read is told there.
  empty=$(curl -sS "$base/chirps" || echo " cut short")
  [ "$empty" = "[]" ] \
    || { echo "FAIL database /chirps — answered ${empty:0:80} over empty tables (want [])"; exit 1; }
  echo "PASS database /chirps — [] over empty tables"
  sql "$DB_NAME" -f "$BENCH_DIR/contract/dataset.sql"
fi
bash "$BENCH_DIR/contract/conformance.sh" "$base"
if [ -n "$reads_database" ]; then
  # As many at once as a measured run, so the SUT opens all its pool lets it. The
  # exit code beside the status: a 200 whose body hangs or is cut is still a 200.
  # Counted, since a curl cut short prints fewer.
  curl -sS --parallel --parallel-immediate --parallel-max "$CONNECTIONS" --max-time "$ANSWER_WITHIN" \
    -o /dev/null -w '%{http_code} %{exitcode}\n' "$base/chirps?n=[1-256]" >"$tmp/burst" || true
  [ "$(grep -cx '200 0' "$tmp/burst")" = 256 ] \
    || { echo "FAIL database /chirps — 256 requests, $CONNECTIONS at once, were not all answered 200, whole and within ${ANSWER_WITHIN}s"; exit 1; }
  held=$(sql postgres -c "SELECT count(*), count(*) FILTER (WHERE ssl), max(version), max(cipher)
    FROM pg_stat_activity JOIN pg_stat_ssl USING (pid)
    WHERE datname = '$DB_NAME' AND backend_type = 'client backend'")
  IFS='|' read -r open encrypted tls_protocol tls_cipher <<<"$held"
  if [ "$open" -lt 1 ] || [ "$encrypted" != "$open" ] || [ "$open" -gt "$DB_POOL" ]; then
    echo "FAIL database — $open connection(s) for a pool of $DB_POOL, $encrypted over TLS"; exit 1
  fi
  echo "PASS database — $open connection(s) for a pool of $DB_POOL, each over $tls_protocol"
  # In an assignment of its own: inside jq's arguments `set -e` sees no failure, and
  # a version the server never gave would be written as an empty one.
  counted=$(sql "$DB_NAME" -c "SELECT current_setting('server_version'),
    (SELECT count(*) FROM authors), (SELECT count(*) FROM chirps)")
  IFS='|' read -r server_version authors chirps <<<"$counted"
  database=$(jq -n --arg server "$server_version" --arg cpus "$server_cpus" \
    --argjson pool "$DB_POOL" --arg protocol "$tls_protocol" --arg cipher "$tls_cipher" \
    --argjson authors "$authors" --argjson chirps "$chirps" \
    --arg sha256 "$(sha256sum "$BENCH_DIR/contract/dataset.sql" | cut -d' ' -f1)" \
    '{server: $server, cpus: $cpus, pool: $pool,
      tls: {mode: "verify-full", protocol: $protocol, cipher: $cipher},
      dataset: {authors: $authors, chirps: $chirps, sha256: $sha256}}')
fi
if [ "$h2c" = "true" ]; then
  [ "$(curl -s --http2-prior-knowledge -o /dev/null -w '%{http_version}' "$base/hello")" = "2" ] \
    || { echo "FAIL h2c — the SUT declares h2c and answered /hello over another version"; exit 1; }
  echo "PASS h2c /hello — HTTP/2 with prior knowledge"
fi

# Read before anything is measured, so one that cannot be read costs no run.
fingerprint=$(bash "$BENCH_DIR/harness/fingerprint.sh" "$PROVIDER_DIR" "$database")

if [ "${GATE_ONLY:-0}" = "1" ]; then echo "=== $id — gate only, done"; exit 0; fi

# The collector too is started before anything is measured, and stopped: none on PATH, or a
# port of its own another process holds, costs no run.
if [ -n "$exported_env" ]; then boot_collector; stop_collector; fi

# Opened before anything is measured too: a label holding a `/`, or a directory
# this run may not write in, costs no run.
mkdir -p "$RESULTS_DIR"
: >"$result.partial"

# ── Measure: the contract's tiers ────────────────────────────────────────────
measure_tier t0 /ping
measure_tier t1 /hello
measure_tier t2 /layered -H "$BEARER"
measure_tier t3 /stream
measure_tier t4 /echo -m POST -T application/json -d "$ECHO_BODY"
measure_tier t5 /large
measure_tier t6 /chirps
measure_tier t7 "$CHIRP"
if [ "$h2c" = "true" ]; then measure_tier t1-h2c /hello --http-version 2; fi
rss_loaded=$(rss)
stop

# ── Measure: the variants a boot of their own carries ────────────────────────
if [ -n "$quiet_env" ]; then
  echo "=== $id — quiet boot ($quiet_env)"
  boot $quiet_env
  measure_tier t1-quiet /hello
  stop
fi
if [ -n "$compressed_env" ]; then
  echo "=== $id — compressed boot ($compressed_env)"
  boot $compressed_env
  encoding=$(curl -sS -D - -o /dev/null -H "$COMPRESSED" "$base/large" \
    | awk -F': ' 'tolower($1)=="content-encoding" {print $2; exit}' | tr -d '\r')
  [ -n "$encoding" ] || { echo "FAIL t5-compressed — the SUT answered /large uncompressed"; exit 1; }
  echo "PASS t5-compressed /large — content-encoding $encoding"
  measure_tier t5-compressed /large -H "$COMPRESSED"
  stop
fi
# accepted <spans|log_records|metric_points> <seconds> — what the collector has taken so
# far, off its own counters; given up on past those seconds, by a line naming the port,
# which curl's own does not for a timeout.
accepted() {
  curl -sS -m "$2" -w '%{onerror}%{stderr}FAIL t1-exported — the collector does not answer on %{url}\n' \
    http://127.0.0.1:8888/metrics \
    | awk -v m="^otelcol_receiver_accepted_$1" '$0 ~ m {n += $NF} END {print n + 0}'
}
# The signal the gate waits for, and the seconds past which none is coming: spans
# where traces export, a batch every 5 s; else log records where logs do, one every
# second; else metric points, which a reader first sends 60 s after the SUT starts.
case " $exported_env " in
  *" OTEL_TRACES_EXPORTER=none "*)
    case " $exported_env " in
      *" OTEL_LOGS_EXPORTER=none "*) gate=metric_points within=90 ;;
      *) gate=log_records within=15 ;;
    esac ;;
  *) gate=spans within=15 ;;
esac
if [ -n "$exported_env" ]; then
  echo "=== $id — exported boot ($exported_env)"
  boot_collector
  boot $exported_env
  # Before the measurement, metrics alone too: a SUT killed at its exit has flushed
  # nothing, and a gate read after it would cost the run every figure.
  deadline=$((SECONDS + within)) taken=0
  while [ "$taken" = 0 ]; do
    remaining=$((deadline - SECONDS))
    [ "$remaining" -ge 0 ] \
      || { echo "FAIL t1-exported — the collector took no $gate from the SUT within ${within}s"; exit 1; }
    sleep 0.1
    # In an assignment of its own, so a collector that no longer answers ends the run.
    # One second at least: curl reads 0 as no bound.
    taken=$(accepted "$gate" $((remaining + 1)))
  done
  echo "PASS t1-exported /hello — the collector takes the SUT's $gate"
  measure_tier t1-exported /hello
  # After the SUT's exit, which flushes what its batch and its reader still held.
  stop
  # What the SDK's own queues refused, read before the console is erased.
  dropped dropped_span_count >"$tmp/t1-exported.spans_dropped"
  dropped dropped_logs_count >"$tmp/t1-exported.log_records_dropped"
  accepted spans "$ANSWER_WITHIN" >"$tmp/t1-exported.spans"
  accepted log_records "$ANSWER_WITHIN" >"$tmp/t1-exported.log_records"
  accepted metric_points "$ANSWER_WITHIN" >"$tmp/t1-exported.metric_points"
  # Alive still, it has held its port since it was up: every count read there is its own.
  kill -0 "$collector" 2>/dev/null || fail_with "COLLECTOR DIED" "$tmp/otelcol.log"
  stop_collector
fi

# ── Assemble provider result ─────────────────────────────────────────────────
tier_json() { # runs[] + medians, straight from oha's own JSON, and the tier's RSS
  local spans=null requests=null records=null points=null spans_dropped=null records_dropped=null
  if [ -f "$tmp/$1.spans" ]; then # an exported tier: what the collector took of what was sent
    spans=$(cat "$tmp/$1.spans"); records=$(cat "$tmp/$1.log_records")
    points=$(cat "$tmp/$1.metric_points")
    spans_dropped=$(cat "$tmp/$1.spans_dropped"); records_dropped=$(cat "$tmp/$1.log_records_dropped")
    requests=$(jq -s '[.[] | (.statusCodeDistribution // {}) | [.[]] | add // 0] | add' \
      "$tmp/$1-warmup.json" "$tmp/$1-run"*.json)
  fi
  jq -s --arg tier "$1" --argjson rss "$(cat "$tmp/$1.rss")" \
    --argjson spans "$spans" --argjson requests "$requests" \
    --argjson records "$records" --argjson points "$points" \
    --argjson spans_dropped "$spans_dropped" --argjson records_dropped "$records_dropped" '{($tier): ({
    runs: .,
    median: {
      rps: ([.[].summary.requestsPerSec] | sort | .[length/2|floor]),
      p50_ms: ([.[].latencyPercentiles.p50 * 1000] | sort | .[length/2|floor]),
      p90_ms: ([.[].latencyPercentiles.p90 * 1000] | sort | .[length/2|floor]),
      p99_ms: ([.[].latencyPercentiles.p99 * 1000] | sort | .[length/2|floor]),
      "p99.9_ms": ([.[].latencyPercentiles["p99.9"] * 1000] | sort | .[length/2|floor]),
      success_rate: ([.[].summary.successRate] | min)
    },
    rss_loaded_kb: $rss
  } + (if $spans == null then {} else {spans_accepted: $spans, spans_dropped: $spans_dropped,
    log_records_accepted: $records, log_records_dropped: $records_dropped,
    metric_points_accepted: $points, requests_sent: $requests} end))}' \
    "$tmp/$1-run"*.json
}
# Through a file, never an argument: Linux caps one argument at 128 KiB, which
# a provider's tiers of oha runs outgrow.
for tier in "${measured[@]}"; do tier_json "$tier"; done | jq -s add >"$tmp/tiers.json"
jq -n \
  --arg name "$name" --arg variant "$variant" --arg label "${BENCH_LABEL:-}" --arg runtime "$runtime" \
  --argjson fingerprint "$fingerprint" \
  --argjson warmup "$WARMUP" --argjson runs "$RUNS" --argjson duration "$DURATION" \
  --argjson connections "$CONNECTIONS" --arg sut_cpus "$SUT_CPUS" --arg load_cpus "$LOAD_CPUS" \
  --argjson cold "$cold_ms" --argjson rss_idle "$rss_idle" --argjson rss_loaded "$rss_loaded" \
  --slurpfile tiers "$tmp/tiers.json" \
  '{provider: $name, variant: $variant, label: (if $label == "" then null else $label end),
    runtime: $runtime, fingerprint: $fingerprint,
    params: {warmup_s: $warmup, runs: $runs, duration_s: $duration, connections: $connections,
      sut_cpus: $sut_cpus, load_cpus: $load_cpus},
    cold_start_ms: $cold, rss_idle_kb: $rss_idle, rss_loaded_kb: $rss_loaded,
    tiers: $tiers[0]}' \
  >"$result.partial"
# A rename, so a write cut short leaves the earlier result whole. The report already
# there was rendered without this result: it goes in the same command, which no
# signal parts.
(trap '' "${ENDING_SIGNALS[@]}"; mv -f "$result.partial" "$result" && rm -f "$RESULTS_DIR/REPORT.md")

echo "=== $id — done → $result"
