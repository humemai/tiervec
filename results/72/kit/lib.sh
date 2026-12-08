# Shared functions of the kit launcher and of selfcheck.sh. Sourced, never run. Needs set -o pipefail in the caller.
corunners() { # the 13 busiest processes; sed reads all of its input, so no writer of the pipe ends with SIGPIPE (141) under pipefail, however long the ps listing is
    ps -eo pid,pcpu,etimes,args --sort=-pcpu | cut -c1-160 | sed -n '1,13p'
}
cpulist() { # the cpus the launcher was confined to at launch ($cpus, from Cpus_allowed_list), one per line; never the live affinity, which a host tool may change during a run
    printf '%s\n' "$cpus" | tr ',' '\n' | awk -F- '{if($2=="")print $1; else for(i=$1;i<=$2;i++)print i}'
}
thr() { # summed core throttle ms of the launch cpus, and the package throttle ms of the first
    local c core=0 first=1 pkg=0
    for c in $(cpulist); do
        core=$((core + $(cat /sys/devices/system/cpu/cpu"$c"/thermal_throttle/core_throttle_total_time_ms)))
        if [ "$first" = 1 ]; then
            pkg=$(cat /sys/devices/system/cpu/cpu"$c"/thermal_throttle/package_throttle_total_time_ms)
            first=0
        fi
    done
    echo "$core $pkg"
}
