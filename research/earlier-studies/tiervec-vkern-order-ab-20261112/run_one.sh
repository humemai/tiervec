#!/usr/bin/env bash
# REMOVE WHEN: humemai/tiervec#105 is merged or closed and the numbers are in it (README.md).
# run_one.sh FAM WL ARM OUTBASE: ONE JVM, one arm of one workload (WL micro = VKernMicro, bench = BenchMain), on the cores in $CPUS (run_ab.sh sets them and holds the timed lock).
# Writes OUTBASE.txt (ENV header, the program's stdout, a "# exit" line), OUTBASE.stderr. The run is void (CHECK ok line replaced by CHECK FAIL identity) when the VKern.class the
# JVM loaded (its IDENT line) is not the one prep.sh recorded for the arm (A and Z: the class directory of SHA_A, B: SHA_B). Arms differ ONLY in which class directory is second on the class path.
set -u
H=$(cd "$(dirname "$0")" && pwd); . "$H/env.sh" || exit 1
CPUS=${CPUS:?CPUS (the study cores) must be set by run_ab.sh}
fam=${1:?FAM}; wl=${2:?WL}; arm=${3:?ARM}; ob=${4:?OUTBASE}
jd=$(fam_jdk "$fam") || { echo "run_one.sh: no family $fam" >&2; exit 2; }
[ -s "$W/ident.env" ] || { echo "run_one.sh: no $W/ident.env (prep.sh has not run)" >&2; exit 2; }
. "$W/ident.env"
case $arm in
  A|Z) main=$MAIN_A; want=$VKERN_SHA_A; fixed=false; sha=$SHA_A;;
  B) main=$MAIN_B; want=$VKERN_SHA_B; fixed=true; sha=$SHA_B;;
  *) echo "run_one.sh: no arm $arm" >&2; exit 2;;
esac
case $wl in
  micro) cls=ai.humem.tiervec.VKernMicro; props=(-Dvm.fixed=$fixed -Dvm.warm=$VM_WARM -Dvm.blocks=$VM_BLOCKS -Dvm.b768=$VM_B768 -Dvm.b128=$VM_B128);;
  bench) cls=ai.humem.tiervec.BenchMain; props=();;
  *) echo "run_one.sh: no workload $wl" >&2; exit 2;;
esac
first=$(awk '/^Cpus_allowed_list/{print $2}' /proc/self/status | sed 's/[-,].*//')
cmd=(taskset -c "$CPUS" "$jd/bin/java" -Xms1g -Xmx1g --add-modules jdk.incubator.vector "${props[@]}" -cp "$HARN:$main" "$cls")
{
  echo "ENV date=$(date -u +%FT%TZ) study=$STUDY fam=$fam wl=$wl arm=$arm tiervec_sha=$sha vkern_sha256_expected=$want fixed=$fixed"
  echo "ENV jdk_home=$jd $(grep -E '^(JAVA_VERSION|IMPLEMENTOR)=' "$jd/release" | tr '\n' ' ')"
  echo "ENV cpus=$CPUS cpu_model=$(awk -F': ' -v c="$first" '/^processor/{p=($2==c)} p&&/^model name/{print $2; exit}' /proc/cpuinfo)"
  echo "ENV governor=$(cat /sys/devices/system/cpu/cpu${first}/cpufreq/scaling_governor 2> /dev/null || echo unknown) no_turbo=$(cat /sys/devices/system/cpu/intel_pstate/no_turbo 2> /dev/null || echo unknown) load_before=$(cut -d' ' -f1-3 /proc/loadavg)"
  echo "ENV classes tree_sha_A=$TREE_SHA_A tree_sha_B=$TREE_SHA_B harness_sha=$HARN_SHA class_path=$HARN:$main"
  echo "ENV command=${cmd[*]}"
} > "$ob.txt"
"${cmd[@]}" < /dev/null > "$ob.out" 2> "$ob.stderr"
rc=$?
got=$(grep -a -m1 '^IDENT ' "$ob.out" | sed -n 's/.* vkern_sha256=\([0-9a-f]*\).*/\1/p')
{
  if [ "$got" = "$want" ]; then cat "$ob.out"; else grep -a -v '^CHECK ok' "$ob.out"; echo "CHECK FAIL identity: the JVM loaded VKern.class sha256 '${got:-none}', arm $arm expects $want"; fi
  echo "# exit $rc $(date -u +%FT%TZ)"
} >> "$ob.txt"
rm -f "$ob.out"
exit "$rc"
