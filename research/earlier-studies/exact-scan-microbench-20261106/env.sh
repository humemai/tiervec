# REMOVE WHEN: the exact-scan-microbench-20261106 study (README.md here) is reported or dropped. Sourced by prep.sh, run_cell.sh, run_all.sh. WRITTEN 2026-11-06, NOT RUN.
BASE=${BASE:-$HOME/build-scratch/exact-scan-micro-20261106}        # disk, not /tmp: jars, two extracted JDKs, class dirs
WHEEL_JVM=~/build-scratch/merged-wheels-pair-release-26.11.1/jvm/arcadedb_jvm-26.11.1-py3-none-manylinux_2_28_x86_64.whl   # jvector 4.0.2 comes from this wheel (the engine a3a5d12457 release pair)
JVM_SHA=fb88664af2e9a52f0a8099e7b0e3d2bceb03437c1658f4c7fc825777b0db8934
DATA=${DATA:-$HOME/build-scratch/vector-quant-screen/data/dbpedia-openai3-1536-1000000}   # base.npy 999000 x 1536 (unit norm), q.npy 1000 x 1536; 768-d = first 768 coordinates renormalised (am_exact.py data)
JARS=$BASE/jars
JDKS=${JDKS:-"21 25"}                                                  # temurin images eclipse-temurin:<v>-jdk, copied out of the image once (prep.sh); never pooled
JDKDIR() { echo "$BASE/jdk$1"; }
# pins: ONE core per thread, all on the 8-11 E-core cluster (T=1: core 8; T=2: 8,9; T=4: 8-11); the graph arm gets 8-11 (the build is parallel). Sidecar on 15 (with_sidecar default). Never 0-3 or 6,7.
cpus_of() { case "$1" in 1) echo 8;; 2) echo 8,9;; 4) echo 8-11;; *) echo 8-11;; esac; }
# JVM flags, fixed and recorded in every cell (INFO jvm_args): the Vector API module is added for BOTH jdks; G1 is forced because a one-core cpuset would otherwise pick SerialGC; no AlwaysPreTouch (RSS stays honest).
JFLAGS=(--add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -XX:+UseG1GC -Xms512m)
xmx_of() { if [ "$1" -ge 900000 ]; then echo 8g; else echo 3g; fi; }   # -Xmx3g up to 300k; 8g for the 1M cell (fp32 data 3 GB as float[][] plus the JVM's own copies and garbage of the chunked load): recorded in INFO jvm_args
# numpy arm (2026-11-07 amendment, README "numpy arm"): kind numpyb<B> (B = query batch 1, 8, 32), JDK-independent; threads = BLAS threads. Exact pins in np/pyproject.toml and np/uv.lock (python 3.14.5, numpy 2.5.4, threadpoolctl 3.6.0; wheels from the uv cache, --offline); versions are also printed in every cell (INFO python, numpy, numpy_blas_build, threadpool).
NP_PY=3.14.5
NP_VENV=${NP_VENV:-$BASE/np-venv}
NP_BATCHES="1 8 32"
NP_THREADS="1 2 4"
np_python() { UV_PROJECT_ENVIRONMENT="$NP_VENV" uv sync --project "$H/np" --frozen --offline --python "$NP_PY" -q >&2 && echo "$NP_VENV/bin/python"; }   # the venv interpreter itself (uv run --with deletes its temporary environment on exit), so the sidecar and the core pin see the python process, not a uv wrapper
