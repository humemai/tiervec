# FAISS adapter for the core bake-off (tiervec#752). Run fetch.sh and build-deps.sh first (they put FAISS and OpenBLAS under FAISS_ROOT, no root needed);
# `make` then builds build/libbk_faiss.so. The OpenBLAS directory goes into the rpath, so the library loads without LD_LIBRARY_PATH.
FAISS_ROOT ?= $(HOME)/build-scratch/bakeoff-third/faiss-adapter
INST := $(FAISS_ROOT)/install
include PIN
CXX ?= g++
# the same level for every candidate (humemai/tiervec#752); ARM keeps the default
MARCH := $(if $(filter x86_64,$(shell uname -m)),-march=x86-64-v3)
CXXFLAGS ?= -O3 $(MARCH) -std=c++20 -fPIC -fopenmp -Wall -Wextra -Wno-unused-parameter -DFAISS_TAG='"$(FAISS_TAG)"' -DFAISS_COMMIT='"$(FAISS_COMMIT)"'

all: build/libbk_faiss.so

.PHONY: all check-pin
check-pin:
	@test -f $(INST)/faiss/lib/libfaiss_avx2.a || test -f $(INST)/faiss/lib64/libfaiss_avx2.a || { echo "run fetch.sh and build-deps.sh first (FAISS_ROOT=$(FAISS_ROOT))" >&2; exit 1; }
	@test "$$(git -C $(FAISS_ROOT)/faiss rev-parse HEAD)" = "$(FAISS_COMMIT)" || { echo "FAISS_ROOT/faiss is not at the pinned commit" >&2; exit 1; }
	@test -z '$(MARCH)' || grep -qx 'CMAKE_CXX_FLAGS:[A-Z]*=$(MARCH)' $(FAISS_ROOT)/build/CMakeCache.txt || { echo '$(FAISS_ROOT) was not built with $(MARCH): run build-deps.sh' >&2; exit 1; }

build/libbk_faiss.so: adapter.cpp Makefile ../common/cpu.h ../common/tags.h ../../include/bakeoff.h PIN check-pin
	mkdir -p build
	@echo 'flags faiss adapter: $(CXX) $(filter -O% -m% -std=%,$(CXXFLAGS))'
	$(CXX) $(CXXFLAGS) -I$(INST)/faiss/include -shared -o $@ adapter.cpp \
	  $$(ls $(INST)/faiss/lib*/libfaiss_avx2.a | head -1) -L$(INST)/openblas/lib -lopenblas -Wl,-rpath,$(INST)/openblas/lib -pthread

# The rebuild of the graph kinds under writes and searches, with ThreadSanitizer and AddressSanitizer. The saved indexes stay in a new folder under build/.
.PHONY: stress
STRESS = $(filter-out -O3,$(CXXFLAGS)) -g -I$(INST)/faiss/include -I../../include stress.cpp adapter.cpp \
  $$(ls $(INST)/faiss/lib*/libfaiss_avx2.a | head -1) -L$(INST)/openblas/lib -lopenblas -Wl,-rpath,$(INST)/openblas/lib -pthread
stress: check-pin
	mkdir -p build
	$(CXX) -O1 -fsanitize=thread -o build/stress-tsan $(STRESS)
	$(CXX) -O2 -fsanitize=address,undefined -o build/stress-asan $(STRESS)
	bash stress.sh
