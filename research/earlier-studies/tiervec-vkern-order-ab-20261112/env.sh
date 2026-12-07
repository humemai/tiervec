# sourced by run_ab.sh, run_one.sh and prep.sh (needs $H = this folder). REMOVE WHEN: humemai/tiervec#105 (the fixed-order lane sum of the JVM graph kernels, closes #104) is merged or closed and the numbers are in it (README.md).
STUDY=tiervec-vkern-order-ab-20261112
W=${W:-$HOME/build-scratch/tiervec-vkern-order-ab-20261112}        # worktrees, class directories, identity files: disk, never /tmp
REPO=~/repos/humemai/tiervec                                  # the clone the two worktrees are made from
SHA_A=70d5dee6c373c7cd547ef3c3c9d685e849c3f820                       # tiervec main, the 0.1.0 code (arms A and Z)
SHA_B=b36c9ce1de4d469bf1cd2ec592dd7f2ff30834b7                       # head of PR 105, branch fix-forged-file-ulp (arm B); set_head.sh moves it
JDK25=${JDK25:-~/build-scratch/exact-scan-micro-20261106/jdk25}   # Temurin 25.0.5
JDK21=${JDK21:-~/build-scratch/exact-scan-micro-20261106/jdk21}   # Temurin 21.0.12; its javac compiles every arm (class files of release 21 run on both JDKs)
FAMS=${FAMS:-"j25 j21"}                                              # two JVM families, each with its own A, B, Z, pairs and verdict
WLS=${WLS:-"micro bench"}                                            # two workloads per family and round: the kernel micro, the GraphTest bench(20000, 1)
fam_jdk() { case $1 in j25) echo "$JDK25";; j21) echo "$JDK21";; *) return 1;; esac; }
WA=$W/wt-${SHA_A:0:10}; WB=$W/wt-${SHA_B:0:10}
MAIN_A=$W/classes-main-${SHA_A:0:10}; MAIN_B=$W/classes-main-${SHA_B:0:10}; HARN=$W/classes-harness
VM_WARM=${VM_WARM:-1000}      # warm-up: 1000 rotations of 10,000 calls per timed cell = 10,000,000 calls of each kernel at each length
VM_BLOCKS=${VM_BLOCKS:-21}    # timed blocks per cell and run; the run's value of a cell is the median of its blocks
VM_B768=${VM_B768:-200000}    # calls per block at n = 768 (about 10 to 20 ms)
VM_B128=${VM_B128:-1000000}   # calls per block at n = 128
listing() { ( cd "$1" && find . -name '*.class' | LC_ALL=C sort | xargs sha256sum ); }   # one line per class file: the identity of a class directory is the sha256 of this text
verify_ident() { # 0 when the three class directories hash to what prep.sh recorded in ident.env
  [ -s "$W/ident.env" ] || return 1
  local TREE_SHA_A TREE_SHA_B HARN_SHA
  . "$W/ident.env"
  [ "$(listing "$MAIN_A" | sha256sum | cut -d' ' -f1)" = "$TREE_SHA_A" ] || return 1
  [ "$(listing "$MAIN_B" | sha256sum | cut -d' ' -f1)" = "$TREE_SHA_B" ] || return 1
  [ "$(listing "$HARN" | sha256sum | cut -d' ' -f1)" = "$HARN_SHA" ] || return 1
}
