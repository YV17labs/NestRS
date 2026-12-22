# shellcheck shell=bash
# Which of the contract's tiers a run covers: those BENCH_TIERS names, as in
# t0,t1, or every one where it is unset or empty. Sourced by conformance.sh and
# by ../harness/run.sh, so that what is measured is what was checked.

# Matched whole: an entry naming no tier would leave out one that was asked for.
tier_list='^(t[0-7](,t[0-7])*)?$'
[[ ${BENCH_TIERS:-} =~ $tier_list ]] \
  || { echo "FAIL BENCH_TIERS — write tiers of the contract, t0 to t7, a comma alone between two: t0,t1"; exit 1; }

# wanted <tier> — whether the run covers the tier, or the one a variant measures.
wanted() { [ -z "${BENCH_TIERS:-}" ] || [[ ",$BENCH_TIERS," == *",${1%%-*},"* ]]; }
