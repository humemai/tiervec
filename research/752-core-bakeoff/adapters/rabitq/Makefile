# RaBitQ-Library adapter for the core bake-off (tiervec#752). Run fetch.sh first; `make` then builds the library (its own CMake, static, Release,
# with its default -march=native: build on the host that runs it) and build/libbk_rabitq.so. Needs g++, cmake or uvx, and OpenMP.
RABITQ_ROOT ?= $(HOME)/build-scratch/bakeoff-third/rabitq
include PIN
CXX ?= g++
CXXFLAGS ?= -O3 -march=native -std=c++17 -fPIC -fopenmp -Wall -Wextra -Wno-unused-parameter -DRABITQ_TAG='"$(RABITQ_TAG)"' -DRABITQ_COMMIT='"$(RABITQ_COMMIT)"'
CMAKE ?= $(shell command -v cmake >/dev/null && echo cmake || echo "uvx cmake")
JOBS ?= 4
BUILD := $(RABITQ_ROOT)/build

all: build/libbk_rabitq.so

# check-pin and library are phony, so `make` always checks the commit; cmake itself rebuilds only what changed
.PHONY: all check-pin library
check-pin:
	@test -f $(RABITQ_ROOT)/src/CMakeLists.txt || { echo "run fetch.sh first (RABITQ_ROOT=$(RABITQ_ROOT))" >&2; exit 1; }
	@test "$$(git -C $(RABITQ_ROOT)/src rev-parse HEAD)" = "$(RABITQ_COMMIT)" || { echo "RABITQ_ROOT/src is not at the pinned commit" >&2; exit 1; }

library: check-pin
	$(CMAKE) -S $(RABITQ_ROOT)/src -B $(BUILD) -DCMAKE_BUILD_TYPE=Release -DRABITQ_BUILD_SAMPLES=OFF -DRABITQ_ENABLE_NATIVE_OPTIMIZATION=ON >/dev/null
	$(CMAKE) --build $(BUILD) -j $(JOBS) --target rabitq_index

build/libbk_rabitq.so: adapter.cpp ../../include/bakeoff.h PIN library
	mkdir -p build
	$(CXX) $(CXXFLAGS) -isystem $(RABITQ_ROOT)/src/include -shared -o $@ adapter.cpp \
	  -Wl,--start-group $$(find $(BUILD) -name 'librabitq_index.a' -o -name 'librabitq_fastscan.a' -o -name 'librabitq_core.a') -Wl,--end-group -pthread
