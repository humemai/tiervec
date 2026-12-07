#!/usr/bin/env bash
# selftest_prep.sh: a stand-in for prep.sh in selftest.sh ONLY (PREP=...): no git, no javac. It makes small fake class directories (arm A and arm B differ in VKern.class only, the harness has its own)
# and writes ident.env the way prep.sh does. Needs STUDY_H (the study folder) and W (the test's build directory) in the environment.
set -u
H=${STUDY_H:?}; . "$H/env.sh" || exit 1
mkdir -p "$MAIN_A/ai/humem/tiervec" "$MAIN_B/ai/humem/tiervec" "$HARN/ai/humem/tiervec"
for d in "$MAIN_A" "$MAIN_B"; do printf 'same\n' > "$d/ai/humem/tiervec/VKernels.class"; printf 'kern\n' > "$d/ai/humem/tiervec/Kern.class"; done
printf 'old order\n' > "$MAIN_A/ai/humem/tiervec/VKern.class"; printf 'fixed order\n' > "$MAIN_B/ai/humem/tiervec/VKern.class"
for c in GraphTest GraphT VKernMicro BenchMain; do printf '%s\n' "$c" > "$HARN/ai/humem/tiervec/$c.class"; done
{ echo "VKERN_SHA_A=$(sha256sum "$MAIN_A/ai/humem/tiervec/VKern.class" | cut -d' ' -f1)"; echo "VKERN_SHA_B=$(sha256sum "$MAIN_B/ai/humem/tiervec/VKern.class" | cut -d' ' -f1)"
  echo "TREE_SHA_A=$(listing "$MAIN_A" | sha256sum | cut -d' ' -f1)"; echo "TREE_SHA_B=$(listing "$MAIN_B" | sha256sum | cut -d' ' -f1)"; echo "HARN_SHA=$(listing "$HARN" | sha256sum | cut -d' ' -f1)"; } > "$W/ident.env"
echo "selftest_prep.sh ok (fake class directories)"
