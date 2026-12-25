# zvec adapter for the core bake-off (tiervec#752). Run fetch.sh and build-deps.sh first; `make` then builds build/libbk_zvec.so.
ZVEC_ROOT ?= $(HOME)/build-scratch/bakeoff-third/zvec
ZVEC_COMMIT := $(shell cat PIN)
CXX ?= g++
MARCH := $(if $(filter x86_64,$(shell uname -m)),-march=x86-64-v3)
CXXFLAGS ?= -O3 $(MARCH) -std=c++17 -fPIC -Wall -Wextra -Wno-unused-parameter -DZVEC_COMMIT='"$(ZVEC_COMMIT)"'
ZVEC_LIB = $(ZVEC_ROOT)/build/lib

all: build/libbk_zvec.so

.PHONY: all check-pin clean
check-pin:
	@test -f $(ZVEC_LIB)/libzvec_c_api.so || { echo "run fetch.sh and build-deps.sh first (ZVEC_ROOT=$(ZVEC_ROOT))" >&2; exit 1; }
	@test "$$(git -C $(ZVEC_ROOT)/zvec rev-parse HEAD)" = "$(ZVEC_COMMIT)" || { echo "ZVEC_ROOT/zvec is not at the pinned commit $(ZVEC_COMMIT)" >&2; exit 1; }

build/libbk_zvec.so: adapter.cpp ../common/cpu.h ../../include/bakeoff.h PIN check-pin
	mkdir -p build
	$(CXX) $(CXXFLAGS) -isystem $(ZVEC_ROOT)/zvec/src/include -shared -o $@ adapter.cpp -L$(ZVEC_LIB) -lzvec_c_api -Wl,-rpath,$(ZVEC_LIB) -pthread

clean:
	rm -rf build
