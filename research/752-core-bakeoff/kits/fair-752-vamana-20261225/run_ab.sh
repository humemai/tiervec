#!/usr/bin/env bash
# The Vamana sibling of fair-752-final-20261225 (humemai/tiervec#752): a copy of its run_ab.sh that reads that kit and its work folder, and runs its
# DiskANN3, its one-graph tiervec, and its Qdrant (the same bytes) beside a new form of tiervec, with the cores held in light sleep during every timed
# run (README.txt). The Worker starts it as `bash ./run_ab.sh` with OUT=<label>:
#   build              copies the driver and the three adapters from the main work folder, checks them, builds tiervec-vamana, conformance, cpu check (untimed)
#   warm-<size>, keep-<size>   as in the main kit (untimed); size 100k or 1m
#   smoke              every name on the main kit's small write and aging streams (untimed)
#   <name>-<size>-write-p-r1..r5, <name>-<size>-aging-e-r1..r5     a main run (timed); name diskann3, tiervec, or tiervec-vamana, and at 1m qdrant
#   <name>-1m-aginglong-e-r1    the long aging run, only for a name that summary says needs it (the main kit's safety rule)
#   summary            a table of this kit's runs only (untimed)
# Code below that no label of this kit reaches is left as it is, so that the difference to the main kit stays small.
# shellcheck disable=SC2154 # names with a lower-case part (MEM_rehearsal, REHEARSAL_N_100k, ...) come from config.env
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
[[ "$OUT" =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] || { echo "bad label $OUT" >&2; exit 2; }
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
MAIN_KIT="${KIT_MAIN_KIT:-${HERE%/*}/fair-752-final-20261225}"
MAIN_KIT="$(cd "$MAIN_KIT" && pwd)" || { echo "no main kit" >&2; exit 2; } # absolute: the script changes into it
(cd "$MAIN_KIT" && sha256sum --quiet -c SHA256SUMS) || { echo "the main kit's files in $MAIN_KIT differ from its SHA256SUMS" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
unset CARGO_TARGET_DIR
: "${WORK:?}"
R="$HERE/results/$OUT"; mkdir -p "$R"
refuse() { echo "CLEAN FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-4}"; }
fail() { refuse "$1" "${2:-3}"; }
[[ "$OUT" =~ ^(build|smoke|summary|(warm|keep)-(100k|1m)|(diskann3|tiervec|tiervec-vamana)-(100k|1m)-(write-p|aging-e)-r[1-5]|qdrant-1m-(write-p|aging-e)-r[1-5]|(diskann3|tiervec|tiervec-vamana|qdrant)-1m-aginglong-e-r1)$ ]] || refuse "unknown label $OUT" 2
[ "$(realpath -m "$WORK")" != "$(realpath -m "$MAIN_WORK")" ] || refuse "WORK is the main kit's work folder" 2
cd "$MAIN_KIT" # versions.tsv, settings.tsv, second.tsv, and the version-test figures are the main kit's, read only
PICKS="$MAIN_KIT/results"
mkdir -p "$WORK/tmp"
case "$(stat -f -c %T "$WORK")" in tmpfs | ramfs) refuse "WORK is in memory ($WORK): its files would count as memory of the runs" ;; esac
export TMPDIR="$WORK/tmp"
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
SRC="$WORK/src"
LIBRARIES="${KIT_LIBRARIES:-faiss qdrant diskann3 vsag rabitq}"
[[ "$DISKANN3" == diskann3 || "$DISKANN3" == diskann3-store ]] || { echo "config.env: DISKANN3 is diskann3 or diskann3-store, not '$DISKANN3'" >&2; exit 2; }
ADAPTER_NAMES="$LIBRARIES" # the adapter folders that are built: both DiskANN3 ones, whichever DISKANN3 names
[[ " $LIBRARIES " != *" diskann3 "* ]] || ADAPTER_NAMES="$LIBRARIES diskann3-store"
TREE="$WORK/driver-$DRIVER_SHA"                      # the driver, the tiervec builds, and the streams of the main runs
FROZEN="$TREE/frozen/research/752-core-bakeoff"; D="$FROZEN/target/release/bakeoff"
ADAPTERS="$WORK/adapters-$DRIVER_SHA-$ADAPTERS_SHA"  # the five other adapters
THIRD="$WORK/third"                                  # FAISS, VSAG, and RaBitQ-Library, fetched and built here at x86-64-v3, one folder for each version of an adapter's folder
tiervec_so() { echo "$TREE/versions/$1/research/752-core-bakeoff/adapters/tiervec/target/release/libbk_tiervec.so"; } # commit
adapter_so() { # adapter folder
    case "$1" in
        qdrant | diskann3 | diskann3-store) echo "$ADAPTERS/src/research/752-core-bakeoff/adapters/$1/target/release/libbk_${1//-/_}.so" ;;
        *) echo "$ADAPTERS/src/research/752-core-bakeoff/adapters/$1/build/libbk_$1.so" ;;
    esac
}
library_so() { if [ "$1" = diskann3 ]; then adapter_so "$DISKANN3"; else adapter_so "$1"; fi; } # library

# --- the names: versions.tsv, and the five libraries with their picked settings ---
declare -A DESIGN=() KIND=() COMMIT=() PARAMS=() LINE=() SETTING=() SETLIB=() SETVERSION=() LIB=() CHOSEN=() THREADS_OF=() STORE_OF=()
VERSIONS=()
while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in '' | '#'*) continue ;; esac
    [[ "$line" != *$'\t\t'* ]] || refuse "versions.tsv: one tab between the columns: $line" 2
    IFS=$'\t' read -r name commit params design _ <<< "$line"
    [[ "$name" =~ ^[a-z0-9]+$ ]] && [[ " $LIBRARIES tiervec summary pick order smoke truth build data rehearsal warm keep " != *" $name "* && "$name" != *b200 ]] || refuse "versions.tsv: bad name '$name'" 2
    [[ "${design:-}" =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] || refuse "versions.tsv: $name: the fourth column is its design, a short name" 2
    [[ "$commit" =~ ^[0-9a-f]{40}$ ]] || refuse "versions.tsv: $name: the commit is 40 hex digits" 2
    [[ "$params" == \{*\} ]] || refuse "versions.tsv: $name: the params are one JSON object" 2
    [ -z "${KIND[$name]:-}" ] || refuse "$name is listed twice" 2
    KIND[$name]=version; COMMIT[$name]="$commit"; PARAMS[$name]="$params"; DESIGN[$name]="$design"; VERSIONS+=("$name")
    LINE[$name]="$name $commit $params driver $DRIVER_SHA"
done < versions.tsv
[ "${#VERSIONS[@]}" -ge 1 ] && [ "${#VERSIONS[@]}" -le 30 ] || refuse "versions.tsv: 1 to 30 versions, found ${#VERSIONS[@]}" 2
while IFS=$'\t' read -r name lib params || [ -n "$name" ]; do # name<TAB>library<TAB>params, any number of lines for a library
    case "$name" in '' | '#'*) continue ;; esac
    [[ " $LIBRARIES " == *" $lib "* && "$name" =~ ^$lib(-[a-z0-9]+)+$ && "$params" == \{*\} ]] || refuse "settings.tsv: bad line of '$name' (<library>-<id>, library, JSON, one tab between)" 2
    [ -z "${SETTING[$name]:-}" ] || refuse "settings.tsv: $name is there twice" 2
    SETTING[$name]="$params"; SETLIB[$name]="$lib" # the library is the second column: a name may have more dashes
done < settings.tsv
# tiervec's candidates are the versions of versions.tsv: each is a setting of library tiervec, run with its own commit
for v in "${VERSIONS[@]}"; do SETTING[tiervec-$v]="${PARAMS[$v]}"; SETLIB[tiervec-$v]=tiervec; SETVERSION[tiervec-$v]="$v"; done
# a DiskANN3 setting on diskann3-store, beside the plain one (config.env DISKANN3)
for s in "${!SETTING[@]}"; do
    [ "${SETLIB[$s]}" != diskann3 ] || { SETTING[$s-store]="${SETTING[$s]}"; SETLIB[$s-store]=diskann3; STORE_OF[$s-store]=1; }
done
# the second settings pass, the names whose runs the pick reads: every version of versions.tsv (tiervec-<version>, so a version's commit changes there
# alone) and the libraries' settings, one a line in second.tsv; <setting>-t1 is the setting with 1 thread
SECOND=()
while IFS=$'\t' read -r name _ || [ -n "$name" ]; do
    case "$name" in '' | '#'*) continue ;; esac
    if [[ "$name" == *-t1 ]]; then
        b="${name%-t1}"; [ -n "${SETTING[$b]:-}" ] || refuse "second.tsv: $name: no setting $b" 2
        SETTING[$name]="${SETTING[$b]}"; SETLIB[$name]="${SETLIB[$b]}"; THREADS_OF[$name]=1
        [ -z "${SETVERSION[$b]:-}" ] || SETVERSION[$name]="${SETVERSION[$b]}"
    fi
    [ -n "${SETTING[$name]:-}" ] || refuse "second.tsv: no setting $name" 2
    [[ " ${SECOND[*]} " != *" $name "* ]] || refuse "second.tsv: $name is there twice" 2
    SECOND+=("$name")
done < second.tsv
for v in "${VERSIONS[@]}"; do [[ " ${SECOND[*]} " == *" tiervec-$v "* ]] || SECOND+=("tiervec-$v"); done
has_setting() { local s; for s in "${SECOND[@]}"; do [ "${SETLIB[$s]}" != "$1" ] || return 0; done; return 1; } # library : in the second pass
# what a run's line records beside its params: 1 thread, and the DiskANN3 adapter when it is not the plain one
line_extra() { # name library
    [ -z "${THREADS_OF[$1]:-}" ] || printf ' threads %s' "${THREADS_OF[$1]}"
    if [ "$2" = diskann3 ] && { [ -n "${STORE_OF[$1]:-}" ] || [ "$DISKANN3" = diskann3-store ]; }; then printf ' adapter diskann3-store'; fi
}
adapter_of() { # setting : the name so_of takes
    if [ "${SETLIB[$1]}" = tiervec ]; then echo "${SETVERSION[$1]}"; elif [ -n "${STORE_OF[$1]:-}" ]; then echo diskann3-store; else echo "${SETLIB[$1]}"; fi
}
core_of() { local x; for x in $SETTING_CORES; do [ "${x%:*}" != "$1" ] || echo "${x#*:}"; done; } # library : p or e, from config.env
for l in $LIBRARIES tiervec; do [[ "$(core_of "$l")" =~ ^[pe]$ ]] || refuse "config.env: SETTING_CORES gives $l no one core type" 2; done
setting_line() { # setting [core] : a tiervec setting records its version's commit too; core: p or e, without it the library's usual one
    local c=""; [ "${SETLIB[$1]}" != tiervec ] || c=" commit ${COMMIT[${SETVERSION[$1]}]}"
    echo "$1 ${SETTING[$1]} driver $DRIVER_SHA adapters $ADAPTERS_SHA n $TUNE_N ops ${TUNE_OPS:-default} seed $TUNE_SEED scored $DEV_SCORED_FIRST+$SCORED effort $DEV_EFFORT_FIRST+$EFFORT core ${2:-$(core_of "${SETLIB[$1]}")}$c$(line_extra "$1" "${SETLIB[$1]}")"
}
pins() { echo "$DRIVER_SHA $ADAPTERS_SHA $TIERVEC_ENTER $DISKANN3 $(sha256sum < settings.tsv | cut -c1-16) $(sha256sum < second.tsv | cut -c1-16) $(cat tiervec-aging.tsv 2> /dev/null | sha256sum | cut -c1-16) $(cat tiervec-1m.tsv 2> /dev/null | sha256sum | cut -c1-16)"; }
chosen_is_current() { [ -f "$PICKS/pick-1m/chosen.tsv" ] && [ "$(cat "$PICKS/pick-1m/PINS" 2> /dev/null)" = "$(pins)" ]; }
# the versions that the pick chose from, as they were then: one added later leaves the pick as it is, a changed line does not
candidates_stand() {
    local v c p d
    [ -s "$PICKS/pick/CANDIDATES" ] || return 1
    while IFS=$'\t' read -r v c p d; do [ "${COMMIT[$v]:-} ${PARAMS[$v]:-} ${DESIGN[$v]:-}" = "$c $p $d" ] || return 1; done < "$PICKS/pick/CANDIDATES"
}
picked_is_current() { [ -s "$PICKS/pick/picked.tsv" ] && [ "$(cat "$PICKS/pick/PINS" 2> /dev/null)" = "$(pins)" ] && candidates_stand; }
if [ -f "$TREE/IMPORTED" ]; then
    libs=""; while IFS= read -r d; do [ -z "$d" ] || libs="$libs${libs:+:}$WORK/$d"; done < "$TREE/IMPORTED"
    export LD_LIBRARY_PATH="$libs"
fi
loaded() { ldd "$1" | awk '$2 == "=>" && $3 ~ /^\// {print $3}'; } # the shared libraries a file loads here
in_work() { loaded "$1" | while IFS= read -r x; do x="$(realpath -s "$x")"; [[ "$x" != "$WORK"/* ]] || echo "$x"; done; } # those of the work folder
programs() { # the driver and every adapter of the present names, each built (check-cpu.sh passes when it is given none)
    local s l
    echo "$D"
    for s in "${VERSIONS[@]}"; do so_of "$s"; done
    for l in $ADAPTER_NAMES; do adapter_so "$l"; done
}
foreign() { # file : a library it loads that must come from the work folder and does not, or one that is missing
    ldd "$1" | grep 'not found' || true
    loaded "$1" | while IFS= read -r x; do
        x="$(realpath -s "$x")"
        case "$x" in "$WORK"/*) ;; *openblas* | *vsag*) echo "$x is not the kit's" ;; /lib/* | /lib64/* | /usr/lib/* | /usr/lib64/*) ;; *) echo "$x is outside the work folder and the system" ;; esac
    done
}
# the clear losers of 100k, one name a line in dropped-100k.txt (from summary; not in SHA256SUMS): no 1m block and no pick-1m has them
dropped=" "
read_dropped() {
    local n
    dropped=" "
    if [ ! -f dropped-100k.txt ]; then
        [ "${KIT_1M_EARLY:-}" = 1 ] || refuse "no dropped-100k.txt: write the names that summary lists as dropped at 100k (an empty file for none); for 1m runs that start before 100k has its result, KIT_1M_EARLY=1" 2
        return 0
    fi
    while IFS= read -r n || [ -n "$n" ]; do
        n="${n//[[:space:]]/}" # a stray space or carriage return is not part of a name
        case "$n" in '' | '#'*) continue ;; esac
        [[ " ${NAMES[*]} " == *" $n "* && "$n" != *b200 ]] || refuse "dropped-100k.txt: no name $n at 100k" 2
        dropped+="$n "
    done < dropped-100k.txt
    [[ "$dropped" != *" tiervec "* ]] || echo "WARNING: dropped-100k.txt has the lead: right only if it fails a limit; a lead keeps its place while its limits do not put it out" | tee -a "$R/console.txt"
}
NAMES=() # after the pick: up to TIERVEC_ENTER versions of tiervec (the lead is `tiervec`, the others tiervec-<version>) and the five libraries
if picked_is_current; then
    while IFS=$'\t' read -r name lib params version; do
        PARAMS[$name]="$params"; NAMES+=("$name")
        if [ "$lib" = tiervec ]; then
            KIND[$name]=version; COMMIT[$name]="${COMMIT[$version]}"; LINE[$name]="$name ${COMMIT[$name]} $params driver $DRIVER_SHA"
        else
            KIND[$name]=library; LIB[$name]="$lib"; LINE[$name]="$name $params driver $DRIVER_SHA adapters $ADAPTERS_SHA"
        fi
    done < "$PICKS/pick/picked.tsv"
    if [ -f "$PICKS/pick/threads.txt" ]; then
        while IFS= read -r name; do [ -z "$name" ] || THREADS_OF[$name]=1; done < "$PICKS/pick/threads.txt"
    fi
    for name in "${NAMES[@]}"; do LINE[$name]+="$(line_extra "$name" "${LIB[$name]:-tiervec}")"; done
    if chosen_is_current; then
        while IFS=$'\t' read -r lib name; do CHOSEN[$lib]="$name"; done < "$PICKS/pick-1m/chosen.tsv"
    fi
else
    NAMES=("${VERSIONS[@]}")
    for l in $LIBRARIES; do NAMES+=("$l"); done
fi
# tiervec-vamana: one commit and one set of params (config.env), built as the main kit builds a version of versions.tsv
[ -n "${PARAMS[diskann3]:-}" ] && [ "${KIND[diskann3]:-}" = library ] && [ -n "${PARAMS[tiervec]:-}" ] && [ "${KIND[qdrant]:-}" = library ] || refuse "the main kit's results/pick is not current" 2
PARAMS[tiervec-vamana]="$VAMANA_PARAMS"; KIND[tiervec-vamana]=version; COMMIT[tiervec-vamana]="$VAMANA_SHA"
LINE[tiervec-vamana]="tiervec-vamana $VAMANA_SHA $VAMANA_PARAMS driver $DRIVER_SHA"
NAMES+=(tiervec-vamana)
so_of() { if [ "${KIND[$1]:-library}" = version ]; then tiervec_so "${COMMIT[$1]}"; else library_so "${LIB[$1]:-$1}"; fi; } # name, library, or adapter folder

MAIN_RANGES=(--first-scored-query "$SCORED_FIRST" --scored-queries "$SCORED" --first-tune-query "$EFFORT_FIRST" --tune-queries "$EFFORT")
DEV_RANGES=(--first-scored-query "$DEV_SCORED_FIRST" --scored-queries "$SCORED" --first-tune-query "$DEV_EFFORT_FIRST" --tune-queries "$EFFORT")
data_line() { echo "driver $DRIVER_SHA pool $POOL_SOURCE queries $QUERIES_SOURCE rows $NEW_START+$NEW_ROWS used $USED_RANGES scored $SCORED_FIRST+$SCORED effort $EFFORT_FIRST+$EFFORT used $USED_QUERIES"; }
runs_in() { # folder : whether it holds a counted run of the main rounds (not a repeat of a settings run)
    local s; for s in $SIZES; do ! compgen -G "$1/*-$s-*-r[1-5]/RAN" > /dev/null || return 0; done; return 1; }
local_runs() { runs_in "$HERE/results"; } # one on this host
main_runs() { # one on this host or, copied to peers/, on another
    local h; ! local_runs || return 0; for h in "$HERE"/peers/*/; do ! runs_in "${h%/}" || return 0; done; return 1; }
# the data line without the folders of the pool and the queries: they differ by host, the files and everything else may not
data_anywhere() { sed -E 's#^(driver [^ ]+ )pool ([^ ]*/)?([^ ]+) queries ([^ ]*/)?([^ ]+) #\1pool \3 queries \5 #'; }
# what the files are, beside what data_line says of them: the queries by content, and a fixed sample of the pool rows the kit uses (4096 of them, evenly
# spread from the first to the last; hashing all of them would take as long as the check)
files_line() {
    local queries pool
    queries="$(sha256sum < "$QUERIES_SOURCE")" || return 1
    pool="$(uv run --no-project python -I -c 'import hashlib, struct, sys
start, rows = int(sys.argv[2]), int(sys.argv[3])
with open(sys.argv[1], "rb") as f:
    _, d = struct.unpack("<II", f.read(8))
    k, h = min(rows, 4096), hashlib.sha256()
    for i in range(k):
        f.seek(8 + (start + i * (rows - 1) // max(k - 1, 1)) * d * 4)
        row = f.read(d * 4)
        if len(row) != d * 4:
            sys.exit(f"{sys.argv[1]}: the file ends before the rows the kit uses")
        h.update(row)
print(d, h.hexdigest())' "$POOL_SOURCE" "$NEW_START" "$NEW_ROWS")" || return 1
    echo "queries sha256 ${queries:0:64} pool dimension ${pool% *} rows sample sha256 ${pool#* }"
}
peers_differ() { # files line of this host : prints why another host's data is not this one's, or nothing
    local h
    for h in "$HERE"/peers/*/; do
        h="${h%/}"
        if [ ! -f "$h/data/OK" ]; then
            ! runs_in "$h" || echo "peers/${h##*/} has main runs and no data/OK: copy that host's whole results folder"
        elif [ "$(data_anywhere < "$h/data/OK")" != "$(data_line | data_anywhere)" ]; then
            echo "the data differ from those of another host (peers/${h##*/}/data/OK): there '$(data_anywhere < "$h/data/OK")', here '$(data_line | data_anywhere)'"
        elif [ "$(cat "$h/data/FILES" 2> /dev/null)" != "$1" ]; then
            echo "the data differ from those of another host (peers/${h##*/}/data/FILES): there '$(cat "$h/data/FILES" 2> /dev/null)', here '$1'"
        fi
    done
}
agree_with_peers() { # refuses with the reason, which names the folder in peers/
    local differ
    [ -f "$HERE/results/data/FILES" ] || ! compgen -G "$HERE/peers/*/data" > /dev/null || refuse "run OUT=data here first: peers/ holds another host's results, to be compared with this host's data"
    differ="$(peers_differ "$(cat "$HERE/results/data/FILES" 2> /dev/null)")"; [ -z "$differ" ] || refuse "$differ"; }
data_checked() { [ "$(cat "$MAIN_KIT/results/data/OK" 2> /dev/null)" = "$(data_line)" ]; } # the main kit's check of the rows and queries
# the exact answers and the aging pools: one folder for each form of the driver's own sources. A commit that moves the pins and leaves these alone reuses them.
TRUTHS="$MAIN_WORK/truth-$(cat "$TREE/KEY" 2> /dev/null || echo unbuilt)"
# A truth file's name carries its rows and query ranges: one made with other ranges is not found (the driver would refuse it as the run's own failure)
files_key() { echo "$*" | sha256sum | cut -c1-8; }
FROM="f$(files_key "$POOL_SOURCE" "$QUERIES_SOURCE" "$NEW_ROWS")" # NEW_ROWS too: a file is checked against it when made
MAIN_AT="$FROM-r$NEW_START-q$SCORED_FIRST+$SCORED-e$EFFORT_FIRST+$EFFORT"
TRUTH_DEV="$TRUTHS/truth-dev-$TUNE_N-${TUNE_OPS:-default}-s$TUNE_SEED-f$(files_key "$POOL_DEV" "$QUERIES_SOURCE")-q$DEV_SCORED_FIRST+$SCORED-e$DEV_EFFORT_FIRST+$EFFORT.bin"
AGING_DEV="$TRUTHS/aging-dev-$TUNE_N-$AGING_OPS_100k-s$TUNE_SEED-w$SETTLE_100k-f$(files_key "$POOL_DEV")"
TRUTH_DEV_AGING="$AGING_DEV-truth-f$(files_key "$QUERIES_SOURCE")-q$DEV_SCORED_FIRST+$SCORED-e$DEV_EFFORT_FIRST+$EFFORT.bin"
setting_aging_line() { # setting core : the aging run of a setting on development rows
    local c=""; [ "${SETLIB[$1]}" != tiervec ] || c=" commit ${COMMIT[${SETVERSION[$1]}]}"
    echo "$1 ${SETTING[$1]} driver $DRIVER_SHA adapters $ADAPTERS_SHA n $TUNE_N aging $AGING_OPS_100k settle $SETTLE_100k seed $TUNE_SEED scored $DEV_SCORED_FIRST+$SCORED effort $DEV_EFFORT_FIRST+$EFFORT core $2$c$(line_extra "$1" "${SETLIB[$1]}")"
}
size_vars() { # size : N, WRITE_OPS, AGING_OPS, SETTLE, TRUTH, AGING_POOL, TRUTH_AGING of it
    [[ " $SIZES " == *" $1 "* ]] || refuse "no size $1 in config.env" 2
    local v
    v="N_$1"; N="${!v}"; v="WRITE_OPS_$1"; WRITE_OPS="${!v}"; v="AGING_OPS_$1"; AGING_OPS="${!v}"; v="SETTLE_$1"; SETTLE="${!v}"
    TRUTH="$TRUTHS/truth-write-$N-${WRITE_OPS:-default}-s$SEED-$MAIN_AT.bin"
    v="AGING_LONG_OPS_$1"; LONG_OPS="${!v:-}"
    aging_files "$AGING_OPS"
}
aging_files() { # ops : the aging pool and the exact answers of a stream of this length
    AGING_POOL="$TRUTHS/aging-pool-$N-$1-s$SEED-w$SETTLE-$FROM-r$NEW_START.bin"
    TRUTH_AGING="$TRUTHS/truth-aging-$N-$1-s$SEED-w$SETTLE-$MAIN_AT.bin"
}
long_stream() { # size : the long aging run's operations and files take the place of the aging run's
    [ -n "$LONG_OPS" ] || refuse "no long aging run at $1" 2
    AGING_OPS="$LONG_OPS"; aging_files "$AGING_OPS"
}
sizes() { # size [test] : what a main run's line records of it
    size_vars "$1"
    [ "${2:-}" != aginglong ] || long_stream "$1"
    echo "size $1 n $N write ${WRITE_OPS:-default} aging $AGING_OPS settle $SETTLE seed $SEED rows $NEW_START+$NEW_ROWS scored $SCORED_FIRST+$SCORED effort $EFFORT_FIRST+$EFFORT"
}

# --- the load of other programs: busy CPU time of the host minus the CPU time of this job's own control group ---
busy() { awk '/^cpu /{print $2+$3+$4+$7+$8+$9}' /proc/stat; }
own() { awk '$1=="usage_usec"{print $2}' "$cg/cpu.stat" 2> /dev/null || echo 0; }
snap() { echo "$(date +%s.%N) $(busy) $(own)"; }
other_cores() { # snapshot before, snapshot after
    awk -v a="$1" -v b="$2" -v hz="$(getconf CLK_TCK)" 'BEGIN{split(a,x," "); split(b,y," "); t=y[1]-x[1]; if(t<=0)t=1; o=((y[2]-x[2])/hz-(y[3]-x[3])/1e6)/t; printf "%.2f\n", o<0?0:o}'
}
watch_load() { # one line a minute, and one for the rest at the end (also for a run shorter than a minute): seconds, other cores, loadavg
    local a b s start n=0; a="$(snap)"; start="${a%%.*}"
    window() { b="$(snap)"; s=$((${b%%.*} - start)); echo -e "$s\t$(other_cores "$a" "$b")\t$(cut -d' ' -f1-3 /proc/loadavg)"; a="$b"; n=$((n + 1)); }
    trap 'kill "${nap:-}" 2> /dev/null || true; b="$(snap)"; [ "$n" -gt 0 ] && [ $((${b%%.*} - ${a%%.*})) -lt 20 ] || window; exit 0' TERM
    while :; do sleep 60 & nap=$!; wait "$nap"; window; done
}

run_one() { # name params threads seed mix n ops pool queries truth out extra... : one run; the label in the result line is $LABEL
    local s="$1" params="$2" threads="$3" seed="$4" mix="$5" n="$6" ops="$7" p="$8" qf="$9" t="${10}" o="${11}" w rc=0; shift 11
    w="$WORK/run/$OUT-$s"; rm -rf "${w:?}"; mkdir -p "$w"
    TMPDIR="$w" "$D" run --adapter "$(so_of "$s")" --pool "$p" --queries "$qf" --truth "$t" --n "$n" ${ops:+--ops "$ops"} --seed "$seed" --mix "$mix" --metric cos \
        --threads "$threads" --effort-grid "$EFFORT_GRID" --label "${LABEL:-$s}" --params "$params" --work "$w" --out "$o" "$@" >> "$R/console.txt" 2>&1 || rc=$?
    rm -rf "${w:?}"; return "$rc"
}
deleted_back() { grep -q '"violations_deleted_returned":[1-9]' "$1"; }
version_3() { [ "$(grep -c '"result_version":3[,}]' "$1")" = "$(wc -l < "$1")" ]; } # every line of the file
truth_rows() { head -c 2000 "$1" | grep -ao '"rows":[0-9]*' | cut -d: -f2; } # pool rows that a truth file's stream takes
warmth() { uv run --no-project python -I -B "$MAIN_KIT/warm.py" "$@"; }
claim() { # cpu core(p|e) memory_gb expect_gb : within a table every claim is the same
    [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || refuse "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
    local q="${HUMEM_HOST_CPU:-}" type_file=/sys/devices/cpu_core/cpus stray max
    [ "${q%.0}" = "$1" ] || refuse "the claim must be $1 cpu, is ${HUMEM_HOST_CPU:-none}" 5
    CORE="$2"; local MEM_GB="$3" EXPECT_GB="$4"
    max="$(cat "$cg/memory.max" 2> /dev/null || echo unknown)"
    # the limit itself, not only what the claim says: cpu.max of the job's control group is quota and period
    [ -n "${KIT_ANY_CPUS:-}" ] || awk -v c="$1" '{exit !($1 != "max" && $1 == c * $2)}' "$cg/cpu.max" 2> /dev/null || refuse "the control group's cpu.max is $(cat "$cg/cpu.max" 2> /dev/null || echo unknown), not a limit of $1 cpu" 5
    if [ -z "${KIT_ANY_MEM:-}" ]; then
        awk -v a="${HUMEM_HOST_MEMORY_GB:-0}" -v b="$MEM_GB" 'BEGIN{exit !(a+0==b+0)}' || refuse "the claim must have memory_gb $MEM_GB, has ${HUMEM_HOST_MEMORY_GB:-none}" 5
        awk -v a="${HUMEM_HOST_EXPECT_GB:-0}" -v b="$EXPECT_GB" 'BEGIN{exit !(a+0==b+0)}' || refuse "the claim must have expect_gb $EXPECT_GB, has ${HUMEM_HOST_EXPECT_GB:-none}" 5
        [ "$max" = "$(awk -v g="$MEM_GB" 'BEGIN{printf "%.0f", g*1024*1024*1024}')" ] || refuse "the control group's memory.max is $max, not the $MEM_GB GiB of config.env" 5
    fi
    [ -z "${KIT_ANY_CPUS:-}" ] || return 0
    [ "$2" = p ] || type_file=/sys/devices/cpu_atom/cpus
    [ -r "$type_file" ] || refuse "this host does not list its core types ($type_file)" 5
    cpu_list() { echo "$1" | awk -F, '{for(i=1;i<=NF;i++){n=split($i,a,"-"); for(c=a[1];c<=a[n];c++) print c}}'; }
    stray="$(grep -vxFf <(cpu_list "$(cat "$type_file")") <(cpu_list "$allowed") || true)"
    [ -z "$stray" ] || refuse "the claim has cpus of another core type than $2: $allowed" 5
}
# Light core sleep, for every timed run: the kernel keeps the limit only while the file is open (fd 3 of this shell, to the end of the run). 10 us is
# MMDBBench's value. KIT_LATENCY_FILE (a plain file for a laptop trial) makes the run not counted
DMA="${KIT_LATENCY_FILE:-/dev/cpu_dma_latency}"
limit_us() { # the device reads as a binary number; the plain file of a trial holds the text that was written
    local v
    if [ -z "${KIT_LATENCY_FILE:-}" ]; then v="$(od -An -t d4 -N4 "$DMA" 2> /dev/null | tr -d ' ')" || v=""
    else v="$(cat "$DMA" 2> /dev/null)" || v=""; [[ ! "$v" =~ ^0x[0-9a-f]{8}$ ]] || v=$((v)); fi
    echo "${v:-unreadable}"
}
light() { [[ "$1" =~ ^[0-9]+$ ]] && [ "$1" -le 10 ]; } # value
cstates() { # when : the idle-state counters of two cpus of the claim
    local c d
    for c in $(echo "$allowed" | awk -F, '{for(i=1;i<=NF;i++){n=split($i,a,"-"); for(c=a[1];c<=a[n];c++) print c}}' | sed -n '1,2p'); do
        for d in /sys/devices/system/cpu/cpu"$c"/cpuidle/state*; do
            [ ! -r "$d/usage" ] || echo "cstate $1: cpu$c $(cat "$d/name") usage $(cat "$d/usage") time $(cat "$d/time")"
        done
    done
}
timed() { # line name params threads seed mix n ops pool queries truth : a counted run with the load beside it
    local line="$1" s="$2" rc=0 a b mon; shift
    [ ! -f "$R/RAN" ] || [ "$(cat "$R/LINE")" != "$line" ] || refuse "$OUT has a counted run already"
    exec 9> "$R/lock"; flock -n 9 || refuse "$OUT is running already"
    # the heat rule needs this counter; a host without it runs nothing timed (never read as zero)
    local heat_file="${KIT_HEAT_FILE:-/sys/devices/system/cpu/cpu0/thermal_throttle/package_throttle_total_time_ms}"
    heat() { local v; v="$(cat "$heat_file" 2> /dev/null)" && [[ "$v" =~ ^[0-9]+$ ]] && printf '%s\t%s\n' "$(date +%s.%N)" "$v"; }
    heat > /dev/null || refuse "cannot read the heat counter $heat_file" 4
    # the limit holds for the whole host: a timed run of the main kit, which is made without it, must not be going beside this one
    local l
    for l in "$MAIN_KIT"/results/*-r[1-5]/lock; do
        [ ! -f "$l" ] || flock -n -s "$l" true || refuse "a timed run of the main kit is going (${l%/lock}): the light sleep would change it; start this run after it" 4
    done
    { exec 3> "$DMA"; } 2> /dev/null || refuse "cannot open $DMA to hold the cores in light sleep" 4
    # as text: bash flushes printf after a newline byte, so the binary value (10 is 0x0a) reaches the kernel in two writes, and it refuses them
    printf 0x0000000a >&3 || refuse "cannot write the light-sleep limit to $DMA" 4
    local held_at_start; held_at_start="$(limit_us)"
    light "$held_at_start" || refuse "the light-sleep limit is $held_at_start us, not 10 or less" 4
    if [ -f "$R/RAN" ]; then # made with other pins or another line: kept, beside the results that are read
        local old; old="$HERE/results/old/$OUT-$(sha256sum < "$R/LINE" | cut -c1-8)"; mkdir -p "$old"
        local f; for f in result.jsonl env.txt load.tsv limit.tsv LINE HOST RAN; do [ ! -f "$R/$f" ] || mv "$R/$f" "$old/$f"; done
        cp "$R/console.txt" "$old/console.txt" 2> /dev/null || true
    fi
    [ ! -f "$R/env.txt" ] || cat "$R/env.txt" >> "$R/attempts.log"
    { date -Is; hostname; echo "label $OUT driver $DRIVER_SHA adapters $ADAPTERS_SHA quota ${HUMEM_HOST_CPU:-none} cpus $allowed"; echo "line $line"
      echo "resources: cpu ${HUMEM_HOST_CPU:-none}, core type $CORE, cpu.max $(cat "$cg/cpu.max" 2> /dev/null || echo unknown), memory.max $(cat "$cg/memory.max" 2> /dev/null || echo unknown), memory_gb ${HUMEM_HOST_MEMORY_GB:-none}, expect_gb ${HUMEM_HOST_EXPECT_GB:-none}, threads $3, WORK $WORK on device $(stat -c %d "$WORK")"
      echo "KIT overrides: $(env | grep '^KIT_' | sort | tr '\n' ' ')"; cat /proc/loadavg
      grep -E 'MemTotal|MemAvailable' /proc/meminfo; sha256sum "$D" "$(so_of "$s")"; in_work "$(so_of "$s")" | xargs -r sha256sum
      echo "light sleep: limit at start $held_at_start us ($DMA)"; cstates before; } > "$R/env.txt"
    echo "$line" > "$R/LINE"; echo "$HOST_LABEL" > "$R/HOST"; : > "$R/result.jsonl"
    watch_load > "$R/load.tsv" 3>&- 9>&- & mon=$!
    local said; said=$(stat -c %s "$R/console.txt" 2> /dev/null || echo 0) # this attempt's output starts here
    held() { echo "quota $1: $(grep -E '^(nr_periods|nr_throttled|throttled_usec) ' "$cg/cpu.stat" 2> /dev/null | tr '\n' ' ')" >> "$R/env.txt"; }
    held "before the run"; a="$(snap)"
    heat > "$R/heat.tsv"
    : > "$R/limit.tsv"
    (while sleep 5; do heat || :; printf '%s\t%s\n' "$(date +%s)" "$(limit_us)" >> "$R/limit.tsv"; done) >> "$R/heat.tsv" 3>&- 9>&- & local warm_watch=$!
    events() { awk -v k="$1" '$1==k{n=$2} END{print n+0}' "$cg/memory.events" 2> /dev/null || echo 0; }
    local oom kills; oom="$(events oom)"; kills="$(events oom_kill)"
    # after an out-of-memory kill the service manager stops the whole job (SIGTERM): caught, so that the run is still recorded. A trapped signal is
    # not ignored by the programs started here, and a stop from outside still ends them
    trap : TERM
    LABEL="$OUT" run_one "$@" "$R/result.jsonl" --cpus "$allowed" "${EXTRA[@]}" 3>&- 9>&- || rc=$?
    trap '' TERM # from here to the verdict, what is started ignores the stop too: a late one must not empty a reading
    b="$(snap)"; held "after the run"; kill "$mon" 2> /dev/null || true; wait "$mon" 2> /dev/null || true
    kill "$warm_watch" 2> /dev/null || true; wait "$warm_watch" 2> /dev/null || true
    heat >> "$R/heat.tsv" || :
    # the rows that a main run reads must still be in memory at its end: a row that was not there was read from disk inside a timed add
    if [ -n "${SPAN:-}" ]; then
        local state=stayed; warmth check "$SPAN" > "$R/pool-end.txt" 2>&1 || state=LEFT
        echo "pool rows at the end of the run: $state memory ($(tail -n 1 "$R/pool-end.txt"))" >> "$R/env.txt"
    fi
    echo "other cores during the run: mean $(other_cores "$a" "$b"), loadavg after $(cat /proc/loadavg)" >> "$R/env.txt"
    echo "driver exit $rc; memory.events: $(tr '\n' ' ' < "$cg/memory.events" 2> /dev/null)" >> "$R/env.txt"
    # before any RAN is written: a run beside a change of what it reads is not counted, whatever it did
    [ "$(main_state)" = "$READS" ] || fail "$s: a file that the run reads changed during it: not counted, run it again" 4
    echo "the pool, truth, and query files did not change during the run" >> "$R/env.txt"
    # before any RAN is written: a run during which the cores could ever sleep deeply is not counted
    local held_at_end highest
    held_at_end="$(limit_us)"; printf '%s\t%s\n' "$(date +%s)" "$held_at_end" >> "$R/limit.tsv"
    highest="$(cut -f2 "$R/limit.tsv" | sort -n | tail -n 1)"
    { echo "light sleep: limit at end $held_at_end us, highest of $(wc -l < "$R/limit.tsv") readings $highest us"; cstates after; } >> "$R/env.txt"
    awk -F'\t' '$2 !~ /^[0-9]+$/ || $2 > 10 {bad = 1} END {exit bad}' "$R/limit.tsv" || fail "$s: the light-sleep limit was above 10 us or unreadable during the run: not counted, run it again" 4
    [ -z "${KIT_LATENCY_FILE:-}" ] || fail "$s: made with KIT_LATENCY_FILE: not counted" 4
    # the run's own limit reached (oom) and a process killed for it (oom_kill): the library's own failure. A kill because the host ran out of memory
    # raises oom_kill alone, and is a kill from outside
    if [ "$(events oom)" -gt "$oom" ] && [ "$(events oom_kill)" -gt "$kills" ]; then echo "killed by the memory limit" > "$R/RAN"; fail "$s: killed by the memory limit (exit $rc): its own failure, counted"; fi
    trap - TERM
    case "$rc" in 129 | 130 | 137 | 143) fail "$s: killed from outside (a stop, or the host's memory): not counted, run it again" 4 ;; 2) fail "$s: the driver refused its arguments: not counted" 4 ;; esac
    if [ "$rc" != 0 ] && tail -c "+$((said + 1))" "$R/console.txt" | grep -E 'No space left on device|Disk quota exceeded|Input/output error' > /dev/null; then fail "$s: the disk failed, not the library: not counted, run it again" 4; fi
    if [ "$rc" != 0 ] || [ "$(wc -l < "$R/result.jsonl")" != 1 ]; then echo "program failed" > "$R/RAN"; fail "$s: no result row (exit $rc)"; fi
    version_3 "$R/result.jsonl" || refuse "$s: the result line is not result_version 3: the pinned driver is not the one this kit reads" 2
    ! deleted_back "$R/result.jsonl" || { echo "a deleted row came back" > "$R/RAN"; fail "$s: a deleted row came back"; }
    # decided on the counter alone, whatever the figures are
    local hot=0 said_heat; said_heat="$(uv run --no-project python -I -B "$MAIN_KIT/heat.py" "$R/heat.tsv" "$R/result.jsonl")" || hot=$?
    echo "$said_heat" >> "$R/env.txt"
    if [ "$hot" != 0 ] && [ -z "${KIT_ANY_HEAT:-}" ]; then fail "$s: $said_heat: not counted, run it again" 4; fi
    echo "result" > "$R/RAN"
}
# a truth file that is there is kept (its bytes do not change with the driver): only its tuning answers are made, after the driver checked its header
gen() { # pool queries n ops mix seed out extra...
    local p="$1" qf="$2" n="$3" ops="$4" mix="$5" seed="$6" o="$7"; shift 7
    if [ -s "$o" ]; then
        "$D" gen --tune-only 1 --pool "$p" --queries "$qf" --n "$n" ${ops:+--ops "$ops"} --mix "$mix" --metric cos --seed "$seed" --out "$o" "$@" >> "$R/console.txt" 2>&1
        return
    fi
    rm -f "$o.tmp.tune"
    # gen writes the tuning queries' answers beside its file, as <file>.tune: both move into place, the truth file last
    "$D" gen --pool "$p" --queries "$qf" --n "$n" ${ops:+--ops "$ops"} --mix "$mix" --metric cos --seed "$seed" --out "$o.tmp" "$@" >> "$R/console.txt" 2>&1 &&
        mv "$o.tmp.tune" "$o.tune" && mv "$o.tmp" "$o"
}
aging_pool() { # source n ops seed settle out extra...
    local src="$1" n="$2" ops="$3" seed="$4" settle="$5" o="$6"; shift 6
    "$D" aging-pool --pool "$src" --out "$o.tmp" --n "$n" --ops "$ops" --seed "$seed" --settle-ops "$settle" "$@" >> "$R/console.txt" 2>&1 && mv "$o.tmp" "$o"
}
# a RaBitQ row whose settings run outgrew its reserve runs again as <row>-room with a larger one, which stands in its place in the pick (pick.py)
room_rows() {
    local s p d c
    for s in "${!SETTING[@]}"; do
        [ "${SETLIB[$s]}" = rabitq ] && [[ "$s" != *-room ]] || continue
        c="$(core_of rabitq)" # run 1 and every repeat on the usual core type: the runs a pick reads
        for d in "$HERE/results/$s-write" "$HERE/results/$s-write-$c-r"[2-5]; do
            [ -f "$d/RAN" ] && [ "$(cat "$d/LINE")" = "$(setting_line "$s" "$c")" ] || continue
            p="$(uv run --no-project python -I -B "$HERE/pick.py" room "$d" "${SETTING[$s]}")" || refuse "${d##*/}: cannot read its result"
            [ -z "$p" ] || { SETTING[$s-room]="$p"; SETLIB[$s-room]=rabitq; [ -z "${THREADS_OF[$s]:-}" ] || THREADS_OF[$s-room]=1; break; }
        done
        [ -z "${SETTING[$s-room]:-}" ] || continue
        for d in "$HERE/results/$s-aging-$c-r"[1-3]; do # its aging runs on development rows too
            [ -f "$d/RAN" ] && [ "$(cat "$d/LINE")" = "$(setting_aging_line "$s" "$c")" ] || continue
            p="$(uv run --no-project python -I -B "$HERE/pick.py" room "$d" "${SETTING[$s]}")" || refuse "${d##*/}: cannot read its result"
            [ -z "$p" ] || { SETTING[$s-room]="$p"; SETLIB[$s-room]=rabitq; [ -z "${THREADS_OF[$s]:-}" ] || THREADS_OF[$s-room]=1; break; }
        done
    done
}
type_word() { if [ "$1" = p ]; then echo performance; else echo efficiency; fi; }
# the memory_gb and expect_gb of a run: the test's figures, and what the driver holds for this library (config.env, BLOCK_ and KEPT_)
claim_gb() { # library size test(write|aging|aginglong)
    local m="MEM_${2}_${3%long}" x="EXPECT_${2}_${3%long}" add
    if [ "$1" = rabitq ]; then add="KEPT_${2}_$3"; echo "$((${!m} + ${!add})) $(awk -v a="${!x}" -v b="${!add}" 'BEGIN{print a+b}')"
    else add="BLOCK_$2"; echo "$((${!m} + ${!add})) ${!x}"; fi
}
host_of() { local v="HOST_$1"; echo "${!v}"; } # size
check_settings() { uv run --no-project python -I -B "$HERE/pick.py" check settings.tsv >> "$R/console.txt" 2>&1 || { tail -n 3 "$R/console.txt"; refuse "settings.tsv is refused" 2; }; }

EXTRA=()
[[ "$OUT" != smoke && "$OUT" != *-write && ! "$OUT" =~ -r[1-5]$ ]] || [ ! -f "$TREE/IMPORTING" ] || refuse "the last build did not finish: run OUT=build again"
# a settings run: <setting>-write on the library's usual core type (its run 1), and <setting>-write-<p|e>-r<2..5>, the same run again on the named core type
SET_NAME=""; SET_CORE=""; KIND_OF_OUT="$OUT"
if [[ "$OUT" =~ ^(.+)-write-([pe])-r[2-5]$ ]]; then
    n="${BASH_REMATCH[1]}"; c="${BASH_REMATCH[2]}"
    [[ "$n" =~ -[0-9]+[km]$ ]] || { SET_NAME="$n"; SET_CORE="$c"; KIND_OF_OUT=repeat-of-write; } # with a size it is a main run
elif [[ "$OUT" == *-write ]]; then SET_NAME="${OUT%-write}"; fi
# the aging run of a setting on development rows: <setting>-aging-<p|e>-r<1..3> (with a size it is a main run)
if [[ "$OUT" =~ ^(.+)-aging-([pe])-r[1-3]$ ]]; then
    n="${BASH_REMATCH[1]}"; c="${BASH_REMATCH[2]}"
    [[ "$n" =~ -[0-9]+[km]$ ]] || { SET_NAME="$n"; SET_CORE="$c"; KIND_OF_OUT=setting-aging; }
fi

case "$KIND_OF_OUT" in
    build)
        data_checked && [ "$(files_line)" = "$(cat "$MAIN_KIT/results/data/FILES" 2> /dev/null)" ] || refuse "the data differ from those the main kit checked (its results/data)"
        exec 9> "$WORK/build.lock"; flock -n 9 || refuse "another build is going"
        export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
        have() { git -C "$SRC" cat-file -e "$1^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$1" || fail "commit $1 is not on GitHub"; }
        unpack() { # folder commit:path... : moved into place when complete
            local to="$1" x; shift
            [ -d "$to" ] && return 0
            rm -rf "${to:?}.new"; mkdir -p "$to.new"
            for x in "$@"; do have "${x%%:*}"; git -C "$SRC" archive "${x%%:*}" "${x#*:}" | tar -x -C "$to.new" || fail "sources $x"; done
            mv "$to.new" "$to"
        }
        conform() { "$D" conformance --adapter "$1" --work "$WORK/tmp" --params "$3" > "$R/conformance-$2.txt" 2>&1 || { tail -n 15 "$R/conformance-$2.txt"; fail "conformance of $2"; }; } # so name params
        mkdir -p "$TREE/versions"; : > "$TREE/IMPORTING" # until every check below has passed
        # the main kit's own programs: copied, never built here. The driver and DiskANN3's adapter are checked against what a main run of diskann3
        # recorded that it ran, the driver's KEY and check-cpu.sh against the checksums that the main kit's build-pack wrote
        z="$MAIN_KIT/results/build-pack/programs.tar.gz"
        [ "$(tar -xzOf "$z" pins | head -n 1)" = "$DRIVER_SHA $ADAPTERS_SHA" ] || refuse "no archive of these pins: $z" 2
        tar -xzOf "$z" programs.sha256 > "$WORK/main-programs.sha256" || fail "cannot read $z"
        : > "$R/copied.sha256"
        copy() { # sum file-under-WORK
            mkdir -p "$(dirname "$WORK/$2")"; cp "$MAIN_WORK/$2" "$WORK/$2.new" && mv "$WORK/$2.new" "$WORK/$2" || fail "no $MAIN_WORK/$2" # a running program keeps its old file
            echo "$1  $WORK/$2" | sha256sum --quiet -c - || fail "$2 differs from the main kit's checksum"
            echo "$1  $2" >> "$R/copied.sha256"
        }
        while read -r sum f; do copy "$sum" "$f"; done < <(grep -E '(/KEY|/check-cpu\.sh)$' "$WORK/main-programs.sha256")
        inner="$(adapter_so "$DISKANN3")"; one="$(tiervec_so "${COMMIT[tiervec]}")"; qd="$(adapter_so qdrant)"
        for x in "diskann3-100k $D" "diskann3-100k $inner" "tiervec-100k $one" "qdrant-1m $qd"; do # main run, file
            run="${x%% *}-write-p-r1"; f="${x#* }"; f="${f#"$WORK"/}"
            sum="$(awk -v f="$MAIN_WORK/$f" '$2 == f {print $1; exit}' "$MAIN_KIT/results/$run/env.txt")"
            [ -n "$sum" ] || refuse "the main kit's run $run records no checksum of $f" 2
            copy "$sum" "$f"
        done
        [ "$(wc -l < "$R/copied.sha256")" = 6 ] || fail "not all of the six files were copied"
        tee -a "$R/console.txt" < "$R/copied.sha256"
        chmod +x "$D"
        # tiervec-vamana: rust/ of its commit beside the adapter and header of DRIVER_SHA, built as the main kit builds a version
        [ -d "$SRC/.git" ] || git clone -q "$REPO" "$SRC" || refuse "cannot clone $REPO"
        git -C "$SRC" fetch -q origin || refuse "cannot fetch from $REPO"
        a=research/752-core-bakeoff
        v="$TREE/versions/$VAMANA_SHA"; so="$(tiervec_so "$VAMANA_SHA")"
        unpack "$v" "$VAMANA_SHA:rust" "$DRIVER_SHA:$a/adapters" "$DRIVER_SHA:$a/include"
        (cd "$v/$a/adapters/tiervec" && TIERVEC_COMMIT="$VAMANA_SHA" cargo build --release --locked) >> "$R/build.log" 2>&1 || { tail -n 30 "$R/build.log"; fail "build of tiervec-vamana ($VAMANA_SHA)"; }
        conform "$so" tiervec-vamana-default '{}'
        conform "$so" tiervec-vamana "$VAMANA_PARAMS"
        bash "$ADAPTERS/src/$a/adapters/check-cpu.sh" "$D" "$inner" "$one" "$qd" "$so" > "$R/cpu.txt.tmp" 2>&1 || { cat "$R/cpu.txt.tmp"; fail "a candidate is not built at the common CPU level"; }
        mv "$R/cpu.txt.tmp" "$R/cpu.txt"; cat "$R/cpu.txt"
        sha256sum "$D" "$inner" "$one" "$qd" "$so" | tee -a "$R/console.txt"
        rm -f "${TREE:?}/IMPORTING" ;;
    rehearsal)
        [ -x "$D" ] && [ -s "$HERE/results/build/cpu.txt" ] || refuse "run OUT=build first"
        claim "$CLAIM_CPU" p "$MEM_rehearsal" "$EXPECT_rehearsal"
        # a copy of the kit with a work folder and results of its own; the builds are the kit's, read only, through links. No main run reads any of it
        exec 8> "$WORK/rehearsal.lock"; flock -n 8 || refuse "another rehearsal is going"
        d="$WORK/rehearsal"; rm -rf "${d:?}"; mkdir -p "$d/kit/results/build" "$d/work"
        cp README.txt config.env run_ab.sh data.py heat.py order.py pick.py pins.sh summary.py warm.py "$d/kit/"
        cp "$HERE/results/build/cpu.txt" "$d/kit/results/build/"
        for x in "$TREE" "$ADAPTERS" "$THIRD"; do [ ! -e "$x" ] || ln -s "$x" "$d/work/$(basename "$x")"; done
        # one setting of each library, two versions of tiervec, and version-test figures that are made up: the choice means nothing here
        awk -F'\t' '/^#/ || !seen[$2]++' settings.tsv > "$d/kit/settings.tsv"
        two=(base); for v in "${VERSIONS[@]}"; do [ "$v" = base ] || { two+=("$v"); break; }; done
        for v in "${two[@]}"; do printf '%s\t%s\t%s\t%s\n' "$v" "${COMMIT[$v]}" "${PARAMS[$v]}" "${DESIGN[$v]}"; done > "$d/kit/versions.tsv"
        for v in "${two[@]}"; do printf '%s\t0.97\t1.0\n' "$v"; done > "$d/kit/tiervec-aging.tsv"
        for v in "${two[@]}"; do printf '%s\t0.97\t1.0\t1.0\t10\t100\n' "$v"; done > "$d/kit/tiervec-1m.tsv"
        # its second pass: those settings, the two versions, and a 1-thread row of Qdrant and RaBitQ
        {
            awk -F'\t' '!/^#/ && NF {print $1}' "$d/kit/settings.tsv"
            awk -F'\t' '!/^#/ && ($2 == "qdrant" || $2 == "rabitq") {print $1 "-t1"}' "$d/kit/settings.tsv"
        } > "$d/kit/second.tsv"
        (cd "$d/kit" && sha256sum README.txt config.env run_ab.sh data.py heat.py order.py pick.py pins.sh second.tsv settings.tsv summary.py warm.py > SHA256SUMS)
        first="$REHEARSAL_FIRST_ROW"; end=$((first + REHEARSAL_ROWS))
        under=(env "KIT_WORK=$d/work" KIT_ANY_HEAT=1 KIT_ANY_MEM=1 KIT_ANY_CPUS=1 "KIT_PICK_HOST=$HOST_LABEL" KIT_1M_EARLY=1 "KIT_HOST_100k=$HOST_LABEL" "KIT_HOST_1m=$HOST_LABEL"
            "KIT_NEW_START=$first" "KIT_NEW_ROWS=$REHEARSAL_ROWS" "KIT_USED_RANGES=$end:$((end + 1))"
            "KIT_SCORED_FIRST=$DEV_SCORED_FIRST" "KIT_EFFORT_FIRST=$DEV_EFFORT_FIRST" KIT_USED_QUERIES=0:500
            "KIT_TUNE_N=$REHEARSAL_TUNE_N" "KIT_N_100k=$REHEARSAL_N_100k" "KIT_AGING_OPS_100k=$REHEARSAL_AGING_OPS_100k" "KIT_SETTLE_100k=$REHEARSAL_SETTLE_100k"
            "KIT_N_1m=$REHEARSAL_N_1m" "KIT_AGING_OPS_1m=$REHEARSAL_AGING_OPS_1m" "KIT_AGING_LONG_OPS_1m=$REHEARSAL_AGING_LONG_OPS_1m" "KIT_SETTLE_1m=$REHEARSAL_SETTLE_1m")
        labels=(data truth-dev truth-dev-aging)
        while IFS= read -r name; do labels+=("$name-write"); done < "$d/kit/second.tsv"
        for v in "${two[@]}"; do labels+=("tiervec-$v-write"); done
        s1="$(awk -F'\t' '!/^#/ && NF {print $1; exit}' "$d/kit/settings.tsv")"
        ds="$(awk -F'\t' '!/^#/ && $2 == "diskann3" {print $1; exit}' "$d/kit/settings.tsv")"
        [ -z "$ds" ] || labels+=("$ds-store-write") # the other DiskANN3 adapter
        labels+=("$s1-aging-p-r1") # one aging run of a setting
        labels+=(pick smoke order truth-100k truth-aging-100k truth-aging-1m)
        read -r -a timed_ones <<< "$REHEARSAL_RUNS"
        [[ " $REHEARSAL_RUNS " != *-1m-write-* ]] || labels+=(truth-1m)
        [[ " $REHEARSAL_RUNS " != *-1m-aginglong-* ]] || labels+=(truth-aginglong-1m)
        labels+=(warm-100k warm-1m "${timed_ones[@]}" summary)
        step() { # label
            local began=$SECONDS
            "${under[@]}" "OUT=$1" bash "$d/kit/run_ab.sh" < /dev/null >> "$R/console.txt" 2>&1 || { local st=$?; tail -n 15 "$R/console.txt"; fail "rehearsal: $1 (its files: $d/kit/results/$1)" "$st"; }
            echo "rehearsal: $1 passed in $((SECONDS - began)) s" | tee -a "$R/console.txt"
        }
        for x in "${labels[@]}"; do
            if [ "$x" = pick ]; then # a RaBitQ row that outgrew its reserve runs again with a larger one before the pick, as in the real chain
                while IFS= read -r name; do
                    [[ "$name" == rabitq-* ]] || continue
                    p="$(uv run --no-project python -I -B "$HERE/pick.py" room "$d/kit/results/$name-write" "${SETTING[${name%-t1}]}")" || fail "rehearsal: cannot read $name-write"
                    [ -z "$p" ] || step "$name-room-write"
                done < "$d/kit/second.tsv"
            fi
            step "$x"
            # there is no pick-1m here, so of a library with two build efforts only round 1 of the 1m write test can run: said right after the pick
            [ "$x" != pick ] || for t in "${timed_ones[@]}"; do
                [[ "$t" =~ ^(.+)-1m-(write|aging|aginglong)-[pe]-r([1-5])$ ]] && [ "${BASH_REMATCH[2]}${BASH_REMATCH[3]}" != write1 ] || continue
                pair="${BASH_REMATCH[1]%b200}"
                ! grep -q "^${pair}b200"$'\t' "$d/kit/results/pick/picked.tsv" || fail "rehearsal: KIT_REHEARSAL_RUNS has $t, and $pair has two build efforts: only its 1m write r1 can run here" 2
            done
        done
        cp "$d/kit/results/summary/table.md" "$R/table.md"
        rm -rf "${d:?}/work/run" "${d:?}/work/tmp" "${d:?}"/work/truth-* ;;
    build-pack)
        [ -f "$TREE/BUILT_HERE" ] && [ -s "$HERE/results/build/cpu.txt" ] || refuse "run OUT=build here first"
        p="$WORK/tmp/pack"; rm -rf "${p:?}"; mkdir -p "$p"
        files=()
        while IFS= read -r f; do
            [ -s "$f" ] || fail "not built: $f"
            bad="$(foreign "$f")"; [ -z "$bad" ] || fail "$f: $bad"
            files+=("$f"); while IFS= read -r x; do files+=("$x"); done < <(in_work "$f")
        done < <(programs)
        files+=("$TREE/KEY" "$ADAPTERS/src/research/752-core-bakeoff/adapters/check-cpu.sh")
        printf '%s\n' "${files[@]}" | sed "s|^$WORK/||" | sort -u > "$p/files"
        for f in "${files[@]}"; do [[ "$f" == "$WORK"/* ]] || fail "outside the work folder: $f"; done
        (cd "$WORK" && xargs -d '\n' sha256sum < "$p/files") > "$p/programs.sha256"
        { echo "$DRIVER_SHA $ADAPTERS_SHA"; for s in "${VERSIONS[@]}"; do echo "${COMMIT[$s]}"; done | sort -u; } > "$p/pins"
        cp "$HERE/results/build/cpu.txt" "$p/cpu.txt"
        tar -czhf "$R/programs.tar.gz" -C "$WORK" -T "$p/files" -C "$p" files programs.sha256 pins cpu.txt || fail "the archive"
        rm -rf "${p:?}"; ls -l "$R/programs.tar.gz" | tee -a "$R/console.txt" ;;
    build-import)
        check_settings
        [ ! -f "$TREE/BUILT_HERE" ] || refuse "this work folder holds its own build: an import does not write over it" 2
        z="$HERE/results/build-pack/programs.tar.gz"; [ -s "$z" ] || refuse "no $z: copy the building host's results/build-pack here"
        p="$WORK/tmp/import"; rm -rf "${p:?}"; mkdir -p "$p"
        tar -xzf "$z" -C "$p" || fail "the archive does not unpack"
        [ "$(head -n 1 "$p/pins")" = "$DRIVER_SHA $ADAPTERS_SHA" ] || refuse "the archive was made with other pins: $(head -n 1 "$p/pins")" 2
        for s in "${VERSIONS[@]}"; do grep -qx "${COMMIT[$s]}" "$p/pins" || refuse "the archive has no build of $s (${COMMIT[$s]}): pack again" 2; done
        (cd "$p" && sha256sum --quiet -c programs.sha256) || fail "a file of the archive differs from its checksum"
        [ "$(cut -c67- "$p/programs.sha256")" = "$(cat "$p/files")" ] || fail "the archive's lists of files differ"
        while IFS= read -r f; do
            [ ! -f "$WORK/$f" ] || cmp -s "$p/$f" "$WORK/$f" || ! main_runs || fail "$f differs from the one that the runs here used"
        done < "$p/files"
        mkdir -p "$TREE"; : > "$TREE/IMPORTING" # until every check below has passed
        rm -f "${ADAPTERS:?}"/*.BUILT "${TREE:?}"/versions/*/BUILT
        while IFS= read -r f; do
            mkdir -p "$WORK/$(dirname "$f")"; cp "$p/$f" "$WORK/$f"
        done < "$p/files"
        chmod +x "$D"
        # the folders of the shared libraries that came along
        dirs="$(grep -E '\.so(\.[0-9]+)*$' "$p/files" | grep -v '/libbk_' | xargs -r -n 1 dirname | sort -u)"
        libs=""; for d in $dirs; do libs="$libs${libs:+:}$WORK/$d"; done
        export LD_LIBRARY_PATH="$libs"
        rm -f "${R:?}/ldd.txt"
        while IFS= read -r f; do
            [ -s "$f" ] || fail "not in the archive: $f"
            { echo "== $f"; ldd "$f"; } >> "$R/ldd.txt"
            bad="$(foreign "$f")"; [ -z "$bad" ] || fail "$f: $bad"
        done < <(programs)
        grep -E '^==|openblas|vsag' "$R/ldd.txt" | sed "s|$WORK/|WORK/|g" | tee -a "$R/console.txt"
        mapfile -t built < <(programs | tail -n +2)
        bash "$ADAPTERS/src/research/752-core-bakeoff/adapters/check-cpu.sh" "$D" "${built[@]}" > "$R/cpu.txt.tmp" 2>&1 || { cat "$R/cpu.txt.tmp"; fail "a candidate does not pass the CPU level here"; }
        conform() { "$D" conformance --adapter "$1" --work "$WORK/tmp" --params "$3" > "$R/conformance-$2.txt" 2>&1 || fail "conformance of $2"; }
        for s in "${VERSIONS[@]}"; do conform "$(so_of "$s")" "$s" '{}'; done
        for l in $ADAPTER_NAMES; do
            params='{}'; [ "$l" != faiss ] || params='{"index":"hnswsq","rerank_k":2000}'
            conform "$(adapter_so "$l")" "$l" "$params"
        done
        for l in $ADAPTER_NAMES; do : > "$ADAPTERS/$l.BUILT"; done
        for s in "${VERSIONS[@]}"; do : > "$TREE/versions/${COMMIT[$s]}/BUILT"; done
        mkdir -p "$HERE/results/build"
        { grep '^flags ' "$p/cpu.txt" || true; cat "$R/cpu.txt.tmp"; } > "$HERE/results/build/cpu.txt"; rm -f "${R:?}/cpu.txt.tmp"
        printf '%s\n' $dirs > "$TREE/IMPORTED"
        rm -f "${TREE:?}/IMPORTING"
        rm -rf "${p:?}"; cat "$HERE/results/build/cpu.txt" ;;
    data)
        # the first check of a host is allowed after another host's main runs: it must be the check that those ran on
        ! local_runs || refuse "main runs exist: the data does not change under them"
        rm -f "${R:?}/OK" "${R:?}/FILES"
        files="$(files_line 2> "$R/files.err")" || { tee -a "$R/console.txt" < "$R/files.err" >&2; fail data; }
        differ="$(peers_differ "$files")"; [ -z "$differ" ] || refuse "$differ"
        uv run --no-project python -I -B "$HERE/data.py" --pool "$POOL_SOURCE" --queries "$QUERIES_SOURCE" --start "$NEW_START" --rows "$NEW_ROWS" \
            --used "$USED_RANGES" --scored "$SCORED_FIRST:$((SCORED_FIRST + SCORED))" --effort "$EFFORT_FIRST:$((EFFORT_FIRST + EFFORT))" \
            --used-queries "$USED_QUERIES" 2>&1 | tee -a "$R/console.txt" || fail data
        echo "$files" > "$R/FILES"; data_line > "$R/OK" ;;
    truth-dev)
        [ -x "$D" ] || refuse "run OUT=build first"
        mkdir -p "$TRUTHS"
        gen "$POOL_DEV" "$QUERIES_SOURCE" "$TUNE_N" "$TUNE_OPS" write "$TUNE_SEED" "$TRUTH_DEV" "${DEV_RANGES[@]}" || fail truth ;;
    truth-dev-aging)
        [ -x "$D" ] || refuse "run OUT=build first"
        mkdir -p "$TRUTHS"
        [ -s "$AGING_DEV.bin" ] || aging_pool "$POOL_DEV" "$TUNE_N" "$AGING_OPS_100k" "$TUNE_SEED" "$SETTLE_100k" "$AGING_DEV.bin" || fail "aging pool"
        gen "$AGING_DEV.bin" "$QUERIES_SOURCE" "$TUNE_N" "$AGING_OPS_100k" aging "$TUNE_SEED" "$TRUTH_DEV_AGING" --settle-ops "$SETTLE_100k" "${DEV_RANGES[@]}" || fail "truth of the aging stream" ;;
    truth-aging-* | truth-aginglong-*)
        [ -x "$D" ] && data_checked || refuse "run OUT=build and OUT=data first"
        size_vars "${OUT##*-}"
        [[ "$OUT" != truth-aginglong-* ]] || long_stream "${OUT##*-}"
        mkdir -p "$TRUTHS"
        if [ ! -s "$AGING_POOL" ]; then
            aging_pool "$POOL_SOURCE" "$N" "$AGING_OPS" "$SEED" "$SETTLE" "$AGING_POOL" --first-row "$NEW_START" || fail "aging pool"
            took="$(grep -o '"ordered":[0-9]*' "$R/console.txt" | tail -n 1 | cut -d: -f2)"
            [ -n "$took" ] && [ "$took" -le "$NEW_ROWS" ] || { rm -f "${AGING_POOL:?}"; fail "the aging stream takes ${took:-?} rows, NEW_ROWS is $NEW_ROWS"; }
        fi
        gen "$AGING_POOL" "$QUERIES_SOURCE" "$N" "$AGING_OPS" aging "$SEED" "$TRUTH_AGING" --settle-ops "$SETTLE" "${MAIN_RANGES[@]}" || fail "truth of the aging stream" ;;
    truth-*)
        [ -x "$D" ] && data_checked || refuse "run OUT=build and OUT=data first"
        size_vars "${OUT#truth-}"
        mkdir -p "$TRUTHS"
        gen "$POOL_SOURCE" "$QUERIES_SOURCE" "$N" "$WRITE_OPS" write "$SEED" "$TRUTH" --first-row "$NEW_START" "${MAIN_RANGES[@]}" || fail truth
        took="$(truth_rows "$TRUTH")"
        [ -n "$took" ] && [ "$took" -le "$NEW_ROWS" ] || { rm -f "${TRUTH:?}" "${TRUTH:?}.tune"; fail "the write stream takes ${took:-?} rows, NEW_ROWS is $NEW_ROWS"; } ;;
    warm-* | keep-*)
        [ -x "$D" ] || refuse "run OUT=build first"
        size="${OUT#*-}"; size_vars "$size"
        [ "$(host_of "$size")" = "$HOST_LABEL" ] || refuse "$size runs on $(host_of "$size") (config.env HOST_$size)" 2
        spans=()
        if [ -s "$TRUTH" ]; then spans+=("$POOL_SOURCE:$NEW_START:$(truth_rows "$TRUTH")"); else echo "not warmed: no truth-$size yet" | tee -a "$R/console.txt"; fi
        if [ -s "$AGING_POOL" ]; then spans+=("$AGING_POOL:0:all"); else echo "not warmed: no truth-aging-$size yet" | tee -a "$R/console.txt"; fi
        if [ -n "$LONG_OPS" ]; then long_stream "$size"; if [ -s "$AGING_POOL" ]; then spans+=("$AGING_POOL:0:all"); else echo "not warmed: no truth-aginglong-$size (only a long run needs it)" | tee -a "$R/console.txt"; fi; fi
        [ "${#spans[@]}" -gt 0 ] || refuse "no truth file of $size here: run the truth steps first"
        need="$(warmth need "${spans[@]}")" || fail warm
        max="$(cat "$cg/memory.max" 2> /dev/null || echo max)"
        # the pages that this job reads count against its limit: below it, the first ones would leave memory again
        [ -n "${KIT_ANY_MEM:-}" ] || [ "$max" = max ] || [ $((need + 1073741824)) -le "$max" ] || refuse "the rows are $((need >> 30)) GiB and more, memory.max is $((max >> 30)) GiB: claim more memory_gb" 5
        how=(warm); [[ "$OUT" != keep-* ]] || how=(keep "$KEEP_HOURS")
        warmth "${how[@]}" "${spans[@]}" 2>&1 | tee -a "$R/console.txt" || fail warm ;;
    *-write)
        s="$SET_NAME"
        [[ "$s" != *-room ]] || room_rows
        [ -n "${SETTING[$s]:-}" ] || refuse "no setting $s in settings.tsv or second.tsv" 2
        l="$(adapter_of "$s")" # a tiervec candidate runs as its version
        check_settings
        [ -s "$(so_of "$l")" ] || refuse "$l is not built: run OUT=build"
        [ -s "$TRUTH_DEV" ] && [ -s "$TRUTH_DEV.tune" ] || refuse "run OUT=truth-dev first"
        [ "$HOST_LABEL" = "$PICK_HOST" ] || refuse "the settings step runs on $PICK_HOST; copy its results/pick here"
        EXTRA=("${DEV_RANGES[@]}")
        # shellcheck disable=SC2154 # from config.env
        SET_CORE="${SET_CORE:-$(core_of "${SETLIB[$s]}")}"
        read -r mem expect <<< "$(claim_gb "${SETLIB[$s]}" 100k write)"
        claim "$TUNE_CPU" "$SET_CORE" "$mem" "$expect"
        timed "$(setting_line "$s" "$SET_CORE")" "$l" "${SETTING[$s]}" "${THREADS_OF[$s]:-$TUNE_THREADS}" "$TUNE_SEED" write "$TUNE_N" "$TUNE_OPS" "$POOL_DEV" "$QUERIES_SOURCE" "$TRUTH_DEV" ;;
    setting-aging)
        s="$SET_NAME"
        [[ "$s" != *-room ]] || room_rows
        [ -n "${SETTING[$s]:-}" ] || refuse "no setting $s in settings.tsv or second.tsv" 2
        l="$(adapter_of "$s")"
        check_settings
        [ -s "$(so_of "$l")" ] || refuse "$l is not built: run OUT=build"
        [ -s "$TRUTH_DEV_AGING" ] && [ -s "$TRUTH_DEV_AGING.tune" ] && [ -s "$AGING_DEV.bin" ] || refuse "run OUT=truth-dev-aging first"
        [ "$HOST_LABEL" = "$PICK_HOST" ] || refuse "the settings step runs on $PICK_HOST"
        EXTRA=("${DEV_RANGES[@]}")
        read -r mem expect <<< "$(claim_gb "${SETLIB[$s]}" 100k aging)"
        claim "$TUNE_CPU" "$SET_CORE" "$mem" "$expect"
        timed "$(setting_aging_line "$s" "$SET_CORE")" "$l" "${SETTING[$s]}" "${THREADS_OF[$s]:-$TUNE_THREADS}" "$TUNE_SEED" aging "$TUNE_N" "$AGING_OPS_100k" "$AGING_DEV.bin" "$QUERIES_SOURCE" "$TRUTH_DEV_AGING" ;;
    pick)
        ! { main_runs && [ -s "$R/picked.tsv" ]; } || refuse "main runs exist: the picked settings and versions do not move"
        check_settings
        for l in $LIBRARIES tiervec; do has_setting "$l" || refuse "second.tsv has no setting of $l" 2; done
        room_rows
        # the second settings pass, and the -room row of a name in it that doubled its reserve
        read_names=("${SECOND[@]}")
        for s in "${SECOND[@]}"; do [ -z "${SETTING[$s-room]:-}" ] || read_names+=("$s-room"); done
        declare -A ran_on=()
        for s in "${read_names[@]}"; do # the runs of one library are compared with each other: one core type
            t="$(grep -o 'core type [pe]' "$HERE/results/$s-write/env.txt" 2> /dev/null | tail -n 1 | cut -d' ' -f3 || true)"
            [ -z "$t" ] || [[ "${ran_on[${SETLIB[$s]}]:-$t}" == "$t" ]] || refuse "the settings runs of ${SETLIB[$s]} mix core types: run them on one" 2
            [ -z "$t" ] || ran_on[${SETLIB[$s]}]="$t"
        done
        for s in "${read_names[@]}"; do
            d="$HERE/results/$s-write"
            [ -f "$d/RAN" ] && [ "$(cat "$d/LINE")" = "$(setting_line "$s")" ] || refuse "$s-write has no run with the present pins"
        done
        : > "$R/repeats.tsv" # the further write runs of those settings (README, close settings): setting, core type, result folder
        : > "$R/aging.tsv" # the aging runs of those settings: the same columns
        for s in "${read_names[@]}"; do
            for d in "$HERE/results/$s-write-"[pe]-r[2-5]; do
                [ -f "$d/RAN" ] || continue
                c="${d%-r[2-5]}"; c="${c##*-}"
                [ "$(cat "$d/LINE")" = "$(setting_line "$s" "$c")" ] || { echo "${d##*/}: made with other pins or another setting, left out" | tee -a "$R/console.txt"; continue; }
                printf '%s\t%s\t%s\n' "$s" "$c" "${d##*/}" >> "$R/repeats.tsv"
            done
            for d in "$HERE/results/$s-aging-"[pe]-r[1-3]; do
                [ -f "$d/RAN" ] || continue
                c="${d%-r[1-3]}"; c="${c##*-}"
                [ "$(cat "$d/LINE")" = "$(setting_aging_line "$s" "$c")" ] || { echo "${d##*/}: made with other pins or another setting, left out" | tee -a "$R/console.txt"; continue; }
                printf '%s\t%s\t%s\n' "$s" "$c" "${d##*/}" >> "$R/aging.tsv"
            done
        done
        for s in "${read_names[@]}"; do
            if [ "${SETLIB[$s]}" = tiervec ]; then v="${SETVERSION[$s]}"; printf '%s\ttiervec\t%s\t%s\t%s\n' "$s" "${SETTING[$s]}" "$v" "${COMMIT[$v]}"
            else printf '%s\t%s\t%s\n' "$s" "${SETLIB[$s]}" "${SETTING[$s]}"; fi
        done > "$R/settings-all.tsv"
        for v in "${VERSIONS[@]}"; do printf '%s\t%s\t%s\t%s\n' "$v" "${COMMIT[$v]}" "${PARAMS[$v]}" "${DESIGN[$v]}"; done > "$R/CANDIDATES"
        for t in tiervec-aging.tsv tiervec-1m.tsv; do
            grep -q '^[^#]' "$t" 2> /dev/null || refuse "$t has no figures: the version tests come first" 2
            cp "$t" "$R/"
        done
        uv run --no-project python -I -B "$HERE/pick.py" settings "$R/settings-all.tsv" "$HERE/results" "$R/picked.tsv" tiervec-aging.tsv tiervec-1m.tsv versions.tsv "$TIERVEC_ENTER" "$R/repeats.tsv" "$R/aging.tsv" 2>&1 | tee -a "$R/console.txt" || fail pick
        pins > "$R/PINS"; cat "$R/picked.tsv" ;;
    pick-1m)
        picked_is_current || refuse "run OUT=pick first"
        read_dropped
        : > "$R/pairs.tsv"
        for n in "${NAMES[@]}"; do
            [[ "$n" == *b200 && "$dropped" != *" ${n%b200} "* ]] || continue
            echo "$n" >> "$R/pairs.tsv"
            for x in "${n%b200}" "$n"; do
                d="$HERE/results/$x-1m-write-p-r1"
                [ -f "$d/RAN" ] && [ "$(cat "$d/LINE")" = "${LINE[$x]} $(sizes 1m)" ] || refuse "$x-1m-write-p-r1 has no run with the present pins"
            done
        done
        uv run --no-project python -I -B "$HERE/pick.py" between "$R/pairs.tsv" "$HERE/results" "$R/chosen.new" 2>&1 | tee -a "$R/console.txt" || fail pick-1m
        # run again, it may add a pair; a choice that 1m runs may have gone on with does not move, and one for a pair now left out stays
        if chosen_is_current; then
            while IFS=$'\t' read -r lib name; do
                new="$(awk -F'\t' -v l="$lib" '$1==l{print $2}' "$R/chosen.new")"
                [ -n "$new" ] || printf '%s\t%s\n' "$lib" "$name" >> "$R/chosen.new"
                [ -z "$new" ] || [ "$new" = "$name" ] || refuse "pick-1m: the choice of $lib would change from $name to $new: it does not move"
            done < "$R/chosen.tsv"
        fi
        mv "$R/chosen.new" "$R/chosen.tsv"
        pins > "$R/PINS" ;;
    smoke)
        [ -x "$D" ] || refuse "run OUT=build first"
        picked_is_current || refuse "run OUT=pick first"
        NAMES=(diskann3 tiervec tiervec-vamana qdrant)
        t="$WORK/tmp/truth-smoke.bin"; p="$WORK/tmp/aging-pool-smoke.bin"; ta="$WORK/tmp/truth-smoke-aging.bin"
        rm -f "$t" "$p" "$ta" # their names do not say what they were made with: made again each time
        gen "$POOL_DEV" "$QUERIES_SOURCE" "$SMOKE_N" "$SMOKE_OPS" write "$TUNE_SEED" "$t" "${DEV_RANGES[@]}" || fail truth
        aging_pool "$POOL_DEV" "$SMOKE_N" "$SMOKE_AGING_OPS" "$TUNE_SEED" "$SMOKE_SETTLE_OPS" "$p" || fail "aging pool"
        gen "$p" "$QUERIES_SOURCE" "$SMOKE_N" "$SMOKE_AGING_OPS" aging "$TUNE_SEED" "$ta" --settle-ops "$SMOKE_SETTLE_OPS" "${DEV_RANGES[@]}" || fail "truth of the aging stream"
        smoke_one() { # name : its two small runs; the .pass file says that both are good
            local s="$1" threads="${THREADS_OF[$1]:-$THREADS}"
            [ -s "$(so_of "$s")" ] || return 1
            rm -f "${R:?}/${s:?}.pass" "${R:?}/${s:?}.jsonl"
            run_one "$s" "${PARAMS[$s]}" "$threads" "$TUNE_SEED" write "$SMOKE_N" "$SMOKE_OPS" "$POOL_DEV" "$QUERIES_SOURCE" "$t" "$R/$s.jsonl" "${DEV_RANGES[@]}" &&
                run_one "$s" "${PARAMS[$s]}" "$threads" "$TUNE_SEED" aging "$SMOKE_N" "$SMOKE_AGING_OPS" "$p" "$QUERIES_SOURCE" "$ta" "$R/$s.jsonl" "${DEV_RANGES[@]}" &&
                [ "$(wc -l < "$R/$s.jsonl")" = 2 ] && version_3 "$R/$s.jsonl" && ! deleted_back "$R/$s.jsonl" || return 1
            echo "${LINE[$s]}" > "$R/$s.pass"
        }
        # untimed, so names go side by side: one for every 2 cores of the claim
        lanes="${HUMEM_HOST_CPU:-2}"; lanes=$((${lanes%.*} / 2)); [ "$lanes" -ge 1 ] || lanes=1
        for s in "${NAMES[@]}"; do
            [ "$(cat "$R/$s.pass" 2> /dev/null)" != "${LINE[$s]}" ] || continue
            while [ "$(jobs -rp | wc -l)" -ge "$lanes" ]; do wait -n || true; done
            smoke_one "$s" &
        done
        wait || true
        bad=()
        for s in "${NAMES[@]}"; do [ "$(cat "$R/$s.pass" 2> /dev/null)" = "${LINE[$s]}" ] || bad+=("$s"); done
        [ "${#bad[@]}" = 0 ] || fail "smoke failed: ${bad[*]}"
        for s in "${NAMES[@]}"; do
            uv run --no-project python -I -c 'import json, sys
for line in open(sys.argv[1]):
    r = json.loads(line)
    c = r["checkpoints"]
    low = min(x["recall"] for x in c)
    print(sys.argv[2], r["mix"], "scored:", r["ops_done"], "of", r["ops"], "operations,", len(c), "checkpoints, lowest recall@10", round(low, 3))' "$R/$s.jsonl" "$s" | tee -a "$R/console.txt" || fail "smoke: no scored rows of $s"
        done ;;
    order)
        # the settings step: the settings of all libraries and the tiervec versions in one mixed order, each library's runs spread evenly over it, so that
        # none runs last as a block; four at once
        if ! picked_is_current && [ "$HOST_LABEL" = "$PICK_HOST" ]; then
            for core in p e; do
                v="SETTING_LANES_$core"; lanes="${!v}"
                read -r mem expect <<< "$(claim_gb faiss 100k write)"; read -r kmem kexpect <<< "$(claim_gb rabitq 100k write)"
                echo "claim of each: cpu $TUNE_CPU, core_type $(type_word "$core"), memory_gb $mem, expect_gb $expect; of a rabitq run memory_gb $kmem, expect_gb $kexpect"
                for s in "${SECOND[@]}"; do [ "$(core_of "${SETLIB[$s]}")" != "$core" ] || echo "${SETLIB[$s]} $s"; done | LC_ALL=C sort |
                    awk '{n[$1]++; row[NR] = $1 " " n[$1] " " $2} END {for (i = 1; i <= NR; i++) {split(row[i], a, " "); printf "%.6f %s %s-write\n", (a[2] - 0.5) / n[a[1]], a[1], a[3]}}' |
                    LC_ALL=C sort | awk -v lanes="$lanes" -v core="$core" 'BEGIN {print "second settings pass, before pick, on " (core == "p" ? "performance" : "efficiency") " cores, " lanes " at a time, in this order (est_hours 0.2 a run):"} {printf "%s%s", (NR % lanes == 1 ? "  " : " "), $3; if (NR % lanes == 0) print ""} END {if (NR % lanes) print ""}'
            done | tee "$R/settings-order.txt"
        fi
        if ! picked_is_current; then
            [ "$HOST_LABEL" = "$PICK_HOST" ] || refuse "run OUT=pick first (or copy results/pick of $PICK_HOST here)"
            echo "The main rounds are printed after OUT=pick."
            echo "CLEAN PASS $OUT" | tee -a "$R/console.txt"; exit 0
        fi
        # every name is an equal in every round
        base=(); extra=(); use=()
        for n in "${NAMES[@]}"; do if [[ "$n" == *b200 ]]; then extra+=("$n"); else base+=("$n"); fi; done
        for l in "${!CHOSEN[@]}"; do use+=("$l=${CHOSEN[$l]}"); done
        has_1m=""; has_100k=""
        for block in $PLAN; do
            [[ "$block" != "$HOST_LABEL":*:1m-* ]] || has_1m=1
            [[ "$block" != "$HOST_LABEL":*:100k-* ]] || has_100k=1
        done
        # a host with both sizes prints the 100k rounds before 100k has said what it drops, and the 1m rounds only after
        later=""; [ -z "$has_1m" ] || [ -z "$has_100k" ] || [ -f dropped-100k.txt ] || [ "${KIT_1M_EARLY:-}" = 1 ] || { later=1; has_1m=""; }
        [ -z "$has_1m" ] || read_dropped
        kept_extra=() # the b200 forms run at 1m only: none of a name that 100k dropped
        for n in "${extra[@]}"; do [[ "$dropped" == *" ${n%b200} "* ]] || kept_extra+=("$n"); done
        extra=("${kept_extra[@]}")
        {
        if [ -n "$has_1m" ]; then left="${dropped# }"; left="${left% }"; echo "1m: left out as dropped at 100k: ${left:-none}"; fi
        for block in $PLAN; do
            IFS=: read -r host core lanes what <<< "$block"
            [ "$host" = "$HOST_LABEL" ] || continue
            args=(); names=()
            for n in "${base[@]}"; do [[ "$what" == 1m-* && "$dropped" == *" $n "* ]] || names+=("$n"); done
            [ "$what" != 1m-write ] || args+=(--first "$(IFS=,; echo "${extra[*]}")")
            [[ "$what" != 1m-* ]] || args+=(--use "$(IFS=,; echo "${use[*]}")")
            size="${what%-*}"; mix="${what#*-}"
            read -r mem expect <<< "$(claim_gb faiss "$size" "$mix")"; read -r kmem kexpect <<< "$(claim_gb rabitq "$size" "$mix")"
            echo "claim of each run of $what: cpu $CLAIM_CPU, core_type $(type_word "$core"), memory_gb $mem, expect_gb $expect; of a rabitq run memory_gb $kmem, expect_gb $kexpect"
            tm="MEM_truth_$size"; tx="EXPECT_truth_$size"; [ "$mix" != aging ] || { tm="MEM_truth_aging_$size"; tx="EXPECT_truth_aging_$size"; }
            echo "claim of $([ "$mix" = aging ] && echo "truth-aging-$size" || echo "truth-$size"): cpu 4, memory_gb ${!tm}, expect_gb ${!tx}"
            wm="MEM_warm_$size"; wx="EXPECT_warm_$size"
            [ "$mix" != write ] || echo "claim of warm-$size on $host, after its truth files and before its main runs: cpu 1, memory_gb ${!wm}, expect_gb ${!wx}"
            v="AGING_LONG_OPS_$size"
            [ "$mix" != aging ] || [ -z "${!v:-}" ] || echo "only for a name that summary says needs the long run: truth-aginglong-$size (the claim of truth-aging-$size), warm-$size, then <name>-$size-aginglong-$core-r1 (the claim of a $what run)"
            [ -z "$later" ] || [[ "$what" != 1m-* ]] || { echo "$what: no rounds yet. Write dropped-100k.txt after the summary of 100k, then OUT=order again"; continue; }
            uv run --no-project python -I -B "$HERE/order.py" "${args[@]}" "$lanes" "$what" "$core" "${names[@]}" || fail order
        done
        } | tee "$R/order.txt"
        [ -s "$R/order.txt" ] || refuse "PLAN has no block for host $HOST_LABEL" 2
        unchosen=() # pairs of build efforts that pick-1m has not decided
        for n in "${extra[@]}"; do [ -n "${CHOSEN[${n%b200}]:-}" ] || unchosen+=("$n"); done
        [ -z "$has_1m" ] || [ "${#unchosen[@]}" = 0 ] || echo "1m: ${unchosen[*]} run round 1 of the write test beside their base setting; then OUT=pick-1m, and OUT=order again. Until then no other 1m run of these libraries starts." | tee -a "$R/order.txt" ;;
    summary)
        [ -s "$HERE/results/build/cpu.txt" ] || refuse "run OUT=build first: no record of the CPU level"
        picked_is_current || refuse "run OUT=pick first (or copy results/pick of $PICK_HOST here)"
        # this kit's runs only: the main kit's runs were made without the light-sleep hold and are never beside these, in no median and no ratio
        compgen -G "$HERE/results/*-r[1-5]/LINE" > /dev/null || refuse "no run of this kit here yet"
        for size in $SIZES; do
            for name in diskann3 tiervec tiervec-vamana qdrant; do
                [[ "$name" != qdrant || "$size" = 1m ]] || continue
                printf '%s\t%s\t%s\n' "$name" "$size" "${LINE[$name]} $(sizes "$size")"
                [ "$size" != 1m ] || printf '%s\t1mlong\t%s\n' "$name" "${LINE[$name]} $(sizes 1m aginglong)"
            done
        done > "$R/names.tsv"
        : > "$R/chosen.tsv" # no pair of build efforts among these names
        uv run --no-project python -I -B "$MAIN_KIT/summary.py" "$HERE" "$R/names.tsv" "$DRIVER_SHA" "$ADAPTERS_SHA" "$R/chosen.tsv" > "$R/rules.md.tmp" || fail summary
        { printf '**This kit'\''s runs only** (tiervec-vamana: tiervec commit `%s`), all with the cores held in light sleep. The main kit'\''s runs had no hold: never compare a figure here with one there. The rules below are applied among these names alone.\n\n' "$VAMANA_SHA"
          printf '## Wake-up delay of each counted run\n\nAdd p50 from the schedule less add p50 of the work itself. A run far above its neighbours was not in light sleep.\n\n'
          uv run --no-project python -I -B -c '
import json
import re
import sys
from pathlib import Path

print("| run | wake-up delay (us) | limit at start (us) | highest reading (us) |\n|---|---|---|---|")
lines = {x.split("\t")[2] for x in Path(sys.argv[2]).read_text().splitlines()}
for d in sorted(Path(sys.argv[1]).glob("*-r[1-5]")):
    if not (d / "RAN").is_file() or (d / "RAN").read_text().strip() != "result":
        continue
    if (d / "LINE").read_text().strip() not in lines:  # an older commit or other pins: summary.py leaves it out too
        continue
    add = json.loads((d / "result.jsonl").read_text())["add"]
    env = (d / "env.txt").read_text()
    start = re.search(r"limit at start (\d+) us", env)
    high = re.search(r"readings (\d+) us", env)
    wake = add["sched_p50_us"] - add["work_p50_us"]
    print(f"| {d.name} | {wake} | {start[1] if start else None} | {high[1] if high else None} |")
' "$HERE/results" "$R/names.tsv" || fail summary
          printf '\n'; cat "$R/rules.md.tmp"
          printf '\nBuilt for, and chosen at run time (this host):\n\n```\n'; sed "s|$WORK/||g" "$HERE/results/build/cpu.txt"; printf '```\n'
        } > "$R/table.md.tmp" && mv "$R/table.md.tmp" "$R/table.md" && rm -f "${R:?}/rules.md.tmp" || fail summary
        cat "$R/table.md" ;;
    *)
        [[ "$OUT" =~ ^([a-z0-9]+(-[a-z0-9]+)?)-([0-9]+[km])-(write|aging|aginglong)-([pe])-r[1-5]$ ]] || refuse "unknown label $OUT" 2
        s="${BASH_REMATCH[1]}"; size="${BASH_REMATCH[3]}"; mix="${BASH_REMATCH[4]}"; core="${BASH_REMATCH[5]}"
        picked_is_current || refuse "run OUT=pick first (or copy results/pick of $PICK_HOST here)"
        [[ " ${NAMES[*]} " == *" $s "* ]] || refuse "no name $s" 2
        [ "$(cat "$HERE/results/smoke/$s.pass" 2> /dev/null)" = "${LINE[$s]}" ] || refuse "run OUT=smoke first: $s has not passed with this line"
        size_vars "$size"
        [ "$mix" != aginglong ] || long_stream "$size"
        [ "$HOST_LABEL" = "$(host_of "$size")" ] || refuse "$size runs on $(host_of "$size") (config.env HOST_$size): a size stays on one host" 2
        # a pair of build efforts: only round 1 of the 1m write test runs both; pick-1m chooses the one that goes on at 1m
        pair="${s%b200}"
        [ "$s" = "$pair" ] || [ "$size" = 1m ] || refuse "$s runs at 1m only" 2
        if [ -n "${KIND[${pair}b200]:-}" ] && [ "$size" = 1m ] && ! { [ "$mix" = write ] && [ "${OUT##*-}" = r1 ]; }; then
            [ -n "${CHOSEN[$pair]:-}" ] || refuse "run OUT=pick-1m first: $pair has two build efforts"
            [ "${CHOSEN[$pair]}" = "$s" ] || refuse "pick-1m chose ${CHOSEN[$pair]} for 1m, not $s" 2
        fi
        if [ "$mix" = write ]; then
            ops="$WRITE_OPS"; p="$POOL_SOURCE"; t="$TRUTH"; EXTRA=(--first-row "$NEW_START" "${MAIN_RANGES[@]}")
        else
            ops="$AGING_OPS"; p="$AGING_POOL"; t="$TRUTH_AGING"; EXTRA=("${MAIN_RANGES[@]}") # the derived file starts at row 0
        fi
        data_checked && [ -s "$t" ] && [ -s "$t.tune" ] && [ -s "$p" ] || refuse "no truth file: run OUT=truth-$size, OUT=truth-aging-$size, or OUT=truth-aginglong-$size"
        if [ "$mix" = write ]; then span="$p:$NEW_START:$(truth_rows "$t")"; else span="$p:0:all"; fi
        read -r mem expect <<< "$(claim_gb "${LIB[$s]:-tiervec}" "$size" "$mix")" # the long aging run claims what the aging run does, and rabitq's more rows
        claim "$CLAIM_CPU" "$core" "$mem" "$expect"
        SPAN="$span"
        warmth check "$span" >> "$R/console.txt" 2>&1 || refuse "the pool rows of this run are not in memory ($(tail -n 1 "$R/console.txt")): run OUT=warm-$size"
        main_state() { stat -c '%n %s %y %z' "$p" "$t" "$t.tune" "$QUERIES_SOURCE"; } # what the run reads of the main kit
        READS="$(main_state)"
        # the settings of the main kit's names stay as they are: the line is the one that its write run records
        [ "$s" = tiervec-vamana ] || [[ "$(cat "$MAIN_KIT/results/$s-$size-write-p-r1/LINE" 2> /dev/null)" == "${LINE[$s]} size "* ]] || refuse "the line differs from that of the main kit's run $s-$size-write-p-r1" 2
        timed "${LINE[$s]} $(sizes "$size" "$mix")" "$s" "${PARAMS[$s]}" "${THREADS_OF[$s]:-$THREADS}" "$SEED" "${mix%long}" "$N" "$ops" "$p" "$QUERIES_SOURCE" "$t" ;;
esac
echo "CLEAN PASS $OUT" | tee -a "$R/console.txt"
