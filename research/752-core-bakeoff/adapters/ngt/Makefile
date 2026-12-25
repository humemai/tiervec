# NGT adapter for the core bake-off (tiervec#752). Run fetch.sh and build-deps.sh first (they put NGT and its static library under NGT_ROOT, no root needed); `make` then builds build/libbk_ngt.so.
NGT_ROOT ?= $(HOME)/build-scratch/bakeoff-third/ngt-adapter
include PIN
CXX ?= g++
MARCH := $(if $(filter x86_64,$(shell uname -m)),-march=x86-64-v3)
CXXFLAGS ?= -O3 $(MARCH) -std=c++17 -fPIC -fopenmp -w -DNGT_TAG='"$(NGT_TAG)"' -DNGT_COMMIT='"$(NGT_COMMIT)"'
NGT_LIB = $(NGT_ROOT)/build/lib/NGT/libngt.a

all: build/libbk_ngt.so

.PHONY: all check-pin clean
check-pin:
	@test -f $(NGT_LIB) || { echo "run fetch.sh and build-deps.sh first (NGT_ROOT=$(NGT_ROOT))" >&2; exit 1; }
	@test "$$(git -C $(NGT_ROOT)/NGT rev-parse HEAD)" = "$(NGT_COMMIT)" || { echo "NGT_ROOT/NGT is not at the pinned commit $(NGT_COMMIT)" >&2; exit 1; }

build/libbk_ngt.so: adapter.cpp ../../include/bakeoff.h PIN check-pin
	mkdir -p build
	$(CXX) $(CXXFLAGS) -isystem $(NGT_ROOT)/NGT/lib -isystem $(NGT_ROOT)/build/lib -isystem $(NGT_ROOT)/build/lib/NGT -shared -o $@ adapter.cpp $(NGT_LIB) -lrt -pthread

clean:
	rm -rf build
