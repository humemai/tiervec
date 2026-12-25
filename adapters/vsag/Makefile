# vsag adapter for the core bake-off (tiervec#752). Run fetch.sh and build-deps.sh first (they put vsag and its build under VSAG_ROOT, no root needed); `make`
# then builds build/libbk_vsag.so. The directory of libvsag.so goes into the rpath, so the adapter loads without LD_LIBRARY_PATH.
VSAG_ROOT ?= $(HOME)/build-scratch/bakeoff-third/vsag-adapter
include PIN
CXX ?= g++
# the same level for every candidate (humemai/tiervec#752); ARM keeps the default
MARCH := $(if $(filter x86_64,$(shell uname -m)),-march=x86-64-v3)
CXXFLAGS ?= -O3 $(MARCH) -std=c++17 -fPIC -Wall -Wextra -Wno-unused-parameter -DVSAG_TAG='"$(VSAG_TAG)"' -DVSAG_COMMIT='"$(VSAG_COMMIT)"'
VSAG_LIB = $(VSAG_ROOT)/build/src

all: build/libbk_vsag.so

.PHONY: all check-pin clean
check-pin:
	@test -f $(VSAG_LIB)/libvsag.so || { echo "run fetch.sh and build-deps.sh first (VSAG_ROOT=$(VSAG_ROOT))" >&2; exit 1; }
	@test "$$(git -C $(VSAG_ROOT)/vsag rev-parse HEAD)" = "$(VSAG_COMMIT)" || { echo "VSAG_ROOT/vsag is not at the pinned commit $(VSAG_COMMIT)" >&2; exit 1; }
	@test -z '$(MARCH)' || grep -qx 'CMAKE_CXX_FLAGS:[A-Z]*=$(MARCH)' $(VSAG_ROOT)/build/CMakeCache.txt || { echo '$(VSAG_ROOT) was not built with $(MARCH): run build-deps.sh' >&2; exit 1; }

build/libbk_vsag.so: adapter.cpp Makefile ../common/cpu.h ../common/tags.h ../../include/bakeoff.h PIN check-pin
	mkdir -p build
	@echo 'flags vsag adapter: $(CXX) $(filter -O% -m% -std=%,$(CXXFLAGS))'
	$(CXX) $(CXXFLAGS) -isystem $(VSAG_ROOT)/vsag/include -isystem $(VSAG_ROOT)/vsag/src -isystem $(VSAG_ROOT)/build/_deps/cpuinfo-src/include -shared -o $@ adapter.cpp -L$(VSAG_LIB) -lvsag -Wl,-rpath,$(VSAG_LIB) -pthread

clean:
	rm -rf build
