# ScaNN adapter for the core bake-off (tiervec#752). Run fetch.sh first; `make` then builds build/libbk_scann.so with the pinned Bazel: the adapter
# becomes a package of the fetched ScaNN tree and links the library's C++ targets statically (no Python package, no TensorFlow). Needs gcc (for libstdc++ and the linker),
# git, curl, and a python3 with its headers (the system one or one from uv python install); everything Bazel writes stays under $SCANN_ROOT. The first build takes several minutes.
SCANN_ROOT ?= $(HOME)/build-scratch/bakeoff-third/scann
include PIN
JOBS ?= 4
PKG := $(SCANN_ROOT)/google-research/scann/bk_adapter

all: build/libbk_scann.so

# phony: bazel itself rebuilds only what changed, and the commit is checked every time
.PHONY: all check-pin build/libbk_scann.so
check-pin:
	@test -f $(SCANN_ROOT)/google-research/scann/MODULE.bazel || { echo "run fetch.sh first (SCANN_ROOT=$(SCANN_ROOT))" >&2; exit 1; }
	@test "$$(git -C $(SCANN_ROOT)/google-research rev-parse HEAD)" = "$(SCANN_COMMIT)" || { echo "SCANN_ROOT is not at the pinned commit" >&2; exit 1; }

build/libbk_scann.so: check-pin
	mkdir -p build $(PKG)
	cp adapter.cpp ../../include/bakeoff.h ../common/cpu.h $(PKG)/
	cp BUILD.adapter $(PKG)/BUILD.bazel
	SCANN_ROOT=$(SCANN_ROOT) JOBS=$(JOBS) bash bazel.sh build --per_file_copt='bk_adapter/.*@-DSCANN_COMMIT="$(SCANN_COMMIT)"' //bk_adapter:libbk_scann.so
	install -m 755 $(SCANN_ROOT)/google-research/scann/bazel-bin/bk_adapter/libbk_scann.so build/libbk_scann.so.new
	mv build/libbk_scann.so.new build/libbk_scann.so
