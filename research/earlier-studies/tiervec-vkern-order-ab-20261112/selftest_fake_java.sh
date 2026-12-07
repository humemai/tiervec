#!/usr/bin/env bash
# selftest_fake_java.sh: a stand-in for $JDK/bin/java in selftest.sh ONLY. It runs no JVM and times nothing: it prints the lines VKernMicro and BenchMain print, with made-up numbers
# (arm B is 1.0 percent slower on dot768 and l2768, 0.2 percent on dotq8768, 3 percent on the 128 cells, 1.5 percent on the bench search, plus noise), so that run_one.sh, run_ab.sh and score.py can be tested.
# Environment of the test: FAKE_BAD_IDENT=1 (arm B reports the wrong VKern.class sha256), FAKE_B_BITS=1 (arm B changes bits: CHECK FAIL, exit 3).
args=("$@"); cp=; cls=
for ((i = 0; i < ${#args[@]}; i++)); do [ "${args[i]}" = "-cp" ] && cp=${args[i+1]}; done
cls=${args[${#args[@]}-1]}; main=${cp#*:}
sha=$(sha256sum "$main/ai/humem/tiervec/VKern.class" | cut -d' ' -f1)
arm=A; case $main in *"$FAKE_SHA_B10"*) arm=B;; esac
[ "$arm" = B ] && [ "${FAKE_BAD_IDENT:-0}" = 1 ] && sha=0000000000000000000000000000000000000000000000000000000000000000
echo "IDENT jdk=25.0.5 lanes=8 q8ok=true vkern_sha256=$sha vkernels_sha256=1111"
noise() { awk -v s="$RANDOM$$" -v sd="$1" 'BEGIN { srand(s); print 1 + sd * ((rand() + rand() + rand() + rand() - 2) * 1.7) }'; }
case $cls in
  *VKernMicro)
    i=0
    for k in dot l2 dotq8; do for n in 768 128 33 17; do
      fb=$(printf '3f81%04x' $((i * 7 + 11))); fl=$fb
      [ "$arm" = B ] && [ $((i % 2)) = 0 ] && { fb=$(printf '3f81%04x' $((i * 7 + 12))); fl=$fb; }
      [ "$arm" = A ] && [ $i = 4 ] && fl=$(printf '3f81%04x' $((i * 7 + 10)))
      same=true; [ "$fb" != "$fl" ] && same=false
      if [ "$arm" = B ] && [ "${FAKE_B_BITS:-0}" = 1 ] && [ $i = 3 ]; then fl=3f800000; same=false; fi
      echo "BITS kernel=$k n=$n first=$fb mid=$fb last=$fl same=$same"; i=$((i + 1)); done; done
    for k in dot l2 dotq8; do for n in 768 128; do
      case $k$n in dot768) base=60;; l2768) base=70;; dotq8768) base=100;; dot128) base=12;; l2128) base=14;; *) base=20;; esac
      case $k$n in dot768|l2768) f=1.010;; dotq8768) f=1.002;; *) f=1.030;; esac
      [ "$arm" = A ] && f=1
      v=$(awk -v b=$base -v f=$f -v z="$(noise 0.004)" 'BEGIN { printf "%.4f", b * f * z }')
      echo "MICRO kernel=$k n=$n ns_med=$v ns_min=$v ns_max=$v first_half_med=$v second_half_med=$v blocks=21"; done; done
    echo "SINK 12345"
    echo "BITS-SUMMARY cells=12 changed=0 fixed=true lanes=8"
    if [ "$arm" = B ] && [ "${FAKE_B_BITS:-0}" = 1 ]; then echo "CHECK FAIL fixed-order: 1 of 12 cells changed bits between the first call and later calls"; exit 3; fi
    echo "CHECK ok vkern-micro" ;;
  *BenchMain)
    f=1; [ "$arm" = B ] && f=1.015
    echo "jdk 25.0.5 lanes=8"; echo "TEST bench 20000 1 thread"
    bt=$(awk -v f=$f -v z="$(noise 0.01)" 'BEGIN { printf "%.1f", 7.5 * f * z }')
    echo "  BENCH n=20000 dim=128 threads=1 build=${bt}s (2650 inserts/s) bytesHeld=15.4 MB"
    for p in "20 72 0.9617" "50 116 0.9930" "100 183 0.9973" "200 395 0.9993" "400 895 1.0000"; do set -- $p
      v=$(awk -v b=$2 -v f=$f -v z="$(noise 0.015)" 'BEGIN { printf "%d", b * f * z + 0.5 }')
      printf '  BENCH n=20000 ef=%-4d recall@10=%s p50=%d us p99=%d us (single thread, warm, 2nd pass)\n' "$1" "$3" "$v" $((v * 2)); done
    echo "  BENCH sealed in 38 ms, bytes 13.0 MB (mutable 15.4 MB)"
    for p in "50 119 0.9930" "100 150 0.9973" "200 310 0.9993"; do set -- $p
      v=$(awk -v b=$2 -v f=$f -v z="$(noise 0.015)" 'BEGIN { printf "%d", b * f * z + 0.5 }')
      printf '  BENCH sealed n=20000 ef=%-4d recall@10=%s p50=%d us p99=%d us\n' "$1" "$3" "$v" $((v * 2)); done
    echo "PASS bench 20000 1 thread (9.5 s)"; echo "RESULT checks=1 failures=0"; echo "CHECK ok vkern-bench" ;;
esac
exit 0
