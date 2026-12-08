# Shared functions of the kit launcher and of selfcheck.sh. Sourced, never run. Needs set -o pipefail in the caller.
corunners() { # the 13 busiest processes; sed reads all of its input, so no writer of the pipe ends with SIGPIPE (141) under pipefail, however long the ps listing is
    ps -eo pid,pcpu,etimes,args --sort=-pcpu | cut -c1-160 | sed -n '1,13p'
}
