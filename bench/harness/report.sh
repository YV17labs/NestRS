#!/usr/bin/env bash
# Render REPORT.md from every <provider>.json in a results directory.
#   usage: report.sh <results-dir>
set -euo pipefail

DIR="${1:?usage: report.sh <results-dir>}"
out="$DIR/REPORT.md"

files=("$DIR"/*.json)
[ -e "${files[0]}" ] || { echo "no provider results in $DIR"; exit 1; }
# A result's name, alike wherever the report gives one.
id='def id: [.provider, .variant, .label // empty] | join("-");'
# Refused or cut short, it leaves no report: an earlier one would be read beside
# results it does not render.
trap 'rm -f "$out"' EXIT
# jq reads an empty file as no value at all, so its provider would be missing
# from the report with nothing said.
for f in "${files[@]}"; do
  jq -es 'any(.tiers | length > 0)' "$f" >/dev/null \
    || { echo "$f holds no result, so $DIR makes no report"; exit 1; }
done
# One report, one database: two figures read from two databases compare nothing.
# What each client negotiated is its own.
if [ "$(jq -s '[.[].fingerprint.database // empty | del(.tls.protocol, .tls.cipher)] | unique | length' "${files[@]}")" -gt 1 ]; then
  echo "the results in $DIR read different databases, so they make no report:"
  jq -r "$id"'"  \(id): \(.fingerprint.database)"' "${files[@]}"
  exit 1
fi

{
  echo "# Bench report — $(basename "$DIR")"
  echo
  # No line speaks for a result it was not read from: two commits of one provider
  # may pin two toolchains and lock two versions.
  jq -rs "$id"'
    def by_result(fact): group_by(fact) | if length == 1 then .[0][0] | fact
      else map("\(.[0] | fact) (\(map(id) | join(", ")))") | join(" / ") end;
    "- **Date**: \(by_result(.fingerprint.date))",
    "- **Host**: \(by_result(.fingerprint | "\(.host) — \(.cpu), \(.cores) cores, kernel \(.kernel)"))",
    "- **Toolchain**: \(by_result(.fingerprint.toolchain | "\(.rustc) · node \(.node) · \(.oha)"))",
    "- **Versions**: \(by_result(.fingerprint.versions | to_entries | map("\(.key) \(.value)") | join(" · ")))",
    "- **Protocol**: \(by_result(.params | "warmup \(.warmup_s)s · \(.runs) runs × \(.duration_s)s · \(.connections) connections · SUT on core(s) \(.sut_cpus), load on \(.load_cpus) — medians across runs"))"' \
    "${files[@]}"
  jq -rs '[.[].fingerprint.database // empty] | if length == 0 then empty else
    .[0] as $read | ([.[].tls | "\(.protocol) \(.cipher)"] | unique | join(" / ")) as $negotiated |
    "- **Database**: Postgres \($read.server) on core(s) \($read.cpus) · pool of \($read.pool) · TLS \($read.tls.mode) (\($negotiated)) · \($read.dataset.authors) authors, \($read.dataset.chirps) chirps (`dataset.sql` \($read.dataset.sha256[0:12]))"
    end' "${files[@]}"
  echo
  echo "| Provider | Tier | RPS | p50 | p90 | p99 | p99.9 | RSS idle | RSS loaded | Cold start |"
  echo "|---|---|---|---|---|---|---|---|---|---|"
  for f in "${files[@]}"; do
    jq -r "$id"'
      def ms: (. * 100 | round) / 100;
      . as $p | (.tiers | to_entries[]) |
      "| \($p | id) | \(.key) | \(.value.median.rps | round) | \(.value.median.p50_ms | ms) ms | \(.value.median.p90_ms | ms) ms | \(.value.median.p99_ms | ms) ms | \(.value.median["p99.9_ms"] | ms) ms | \($p.rss_idle_kb / 1024 | round) MB | \((.value.rss_loaded_kb // $p.rss_loaded_kb) / 1024 | round) MB | \($p.cold_start_ms) ms |"' \
      "$f"
  done
  echo
  jq -r "$id"'. as $p | .tiers | to_entries[] | select(.value.spans_accepted != null) |
    .key as $tier | .value as $t | def share(n): n * 1000 / $t.requests_sent | round / 10;
    [ (if $t.spans_accepted > 0 then "\($t.spans_accepted) spans (\(share($t.spans_accepted))%)" else empty end),
      (($t.log_records_accepted // 0) as $n | if $n > 0 then "\($n) log records (\(share($n))%)" else empty end),
      (($t.metric_points_accepted // 0) as $n | if $n > 0 then "\($n) metric points" else empty end)
    ] | join(", ") as $took |
    (if ($t | has("spans_dropped") | not) then ""
     elif $t.spans_dropped == null then "; what its export queues dropped is unread: the SUT did not exit cleanly"
     else
      [ (if $t.spans_dropped > 0 then "\($t.spans_dropped) spans" else empty end),
        (if $t.log_records_dropped > 0 then "\($t.log_records_dropped) log records" else empty end)
      ] | "; its export queues dropped " + (if length == 0 then "none" else join(", ") end)
    end) as $dropped |
    "- **\($p | id) \($tier)**: of the \($t.requests_sent) requests sent, the collector took \($took)\($dropped)"' \
    "${files[@]}"
  echo
  echo "RSS loaded is the SUT's once each tier's last run ended. A tier named"
  echo "\`t1-h2c\`, \`t1-quiet\`, \`t5-compressed\` or \`t1-exported\` is a variant its"
  echo "provider declares (\`contract/CONTRACT.md\`), never compared with a provider"
  echo "that does not."
  echo
  echo "Raw per-run oha output lives beside this file in \`*.json\`. A number"
  echo "without its fingerprint is not a result — see \`../../README.md\` for the"
  echo "protocol and its limits."
} >"$out"
trap - EXIT

echo "wrote $out"
cat "$out"
