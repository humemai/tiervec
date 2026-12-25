# usearch adapter for the core bake-off (tiervec#752). `make` builds build/libbk_usearch.so; the library source and NumKong (its SIMD kernels, run-time
# dispatch) are fetched at their pinned commits by fetch.sh (not vendored). usearch is a header-only C++ library: the adapter uses index_dense_t
# directly, because the C header (usearch.h) has no compact, no isolate and no thread control.
USEARCH_DIR ?= $(HOME)/build-scratch/bakeoff-third/usearch
USEARCH_COMMIT := $(shell cat PIN)
CXX ?= g++
# -DNDEBUG: usearch's own release build; without it every usearch_assert_m is a run-time check
MARCH := $(if $(filter x86_64,$(shell uname -m)),-march=x86-64-v3)
CXXFLAGS ?= -O3 $(MARCH) -std=c++17 -fPIC -Wall -Wextra -Wno-unused-parameter -DUSEARCH_USE_NUMKONG=1 -DNK_DYNAMIC_DISPATCH=1 -DUSEARCH_USE_OPENMP=0 -DNDEBUG -DUSEARCH_COMMIT='"$(USEARCH_COMMIT)"'

all: build/libbk_usearch.so

# check-pin is phony, so `make` always checks the commit and rebuilds: a library built from another commit is never reused
.PHONY: all check-pin clean
check-pin:
	@test -f $(USEARCH_DIR)/include/usearch/index_dense.hpp -a -f $(USEARCH_DIR)/nkbuild/libnumkong.so || { echo "run fetch.sh first (USEARCH_DIR=$(USEARCH_DIR))" >&2; exit 1; }
	@test "$$(git -C $(USEARCH_DIR) rev-parse HEAD)" = "$(USEARCH_COMMIT)" || { echo "USEARCH_DIR is not at the pinned commit $(USEARCH_COMMIT)" >&2; exit 1; }

build/libbk_usearch.so: adapter.cpp ../../include/bakeoff.h PIN check-pin
	mkdir -p build
	$(CXX) $(CXXFLAGS) -isystem $(USEARCH_DIR)/include -isystem $(USEARCH_DIR)/numkong/include -shared -o $@ adapter.cpp \
	  -L$(USEARCH_DIR)/nkbuild -lnumkong -Wl,-rpath,$(USEARCH_DIR)/nkbuild -pthread

clean:
	rm -rf build
