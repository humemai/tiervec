# hnswlib adapter for the core bake-off (tiervec#752). `make` builds build/libbk_hnswlib.so; the library source is fetched at its pinned commit
# by fetch.sh (not vendored). -mavx2 -mfma: hnswlib picks its SIMD distance at compile time; every host of the bake-off has both.
HNSWLIB_DIR ?= $(HOME)/build-scratch/bakeoff-third/hnswlib
HNSWLIB_COMMIT := $(shell cat PIN)
CXX ?= g++
MARCH := $(if $(filter x86_64,$(shell uname -m)),-march=x86-64-v3)
CXXFLAGS ?= -O3 $(MARCH) -std=c++17 -fPIC -Wall -Wextra -Wno-unused-parameter -DHNSWLIB_COMMIT='"$(HNSWLIB_COMMIT)"'

all: build/libbk_hnswlib.so

# check-pin is phony, so `make` always checks the commit and rebuilds (about ten seconds): a library built from another commit is never reused
.PHONY: all check-pin clean
check-pin:
	@test -f $(HNSWLIB_DIR)/hnswlib/hnswlib.h || { echo "run fetch.sh first (HNSWLIB_DIR=$(HNSWLIB_DIR))" >&2; exit 1; }
	@test "$$(git -C $(HNSWLIB_DIR) rev-parse HEAD)" = "$(HNSWLIB_COMMIT)" || { echo "HNSWLIB_DIR is not at the pinned commit $(HNSWLIB_COMMIT)" >&2; exit 1; }

build/libbk_hnswlib.so: adapter.cpp ../common/tags.h ../../include/bakeoff.h PIN check-pin
	mkdir -p build
	$(CXX) $(CXXFLAGS) -isystem $(HNSWLIB_DIR) -shared -o $@ adapter.cpp -pthread

clean:
	rm -rf build
