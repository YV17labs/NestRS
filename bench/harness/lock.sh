# Sourced by what builds or runs a SUT: takes the machine's one bench, on descriptor 9 until
# the script exits, or ends it. Two at once would share cores, and rebuild a binary the other
# has yet to boot. Opened to read: another user's file in /tmp takes no writer.
lock=/tmp/nestrs-bench.lock
[ -e "$lock" ] || (umask 022 && : >>"$lock")
exec 9<"$lock"
flock -n 9 || { echo "FAIL — another run or build is in progress on this machine: wait for its end"; exit 1; }
