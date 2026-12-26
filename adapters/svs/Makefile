# SVS adapters for the benchmark. `bash fetch.sh && make -j2` builds build/libbk_svs.so (the concurrent index) and
# build/libbk_svs_plain.so (the plain index, which also has the 8-bit scalar quantizer). SVS is header-only C++20; it is built the way its own CMake builds
# it, but for the CPU level that every library here gets (-march=x86-64-v3), with two distance-kernel objects (AVX2 for haswell, AVX-512 for
# cascadelake) that it selects between at run time.
# Build on the machine that runs the adapter. One library takes a few minutes and about 2 GB of memory.
SVS_ROOT ?= $(HOME)/build-scratch/bakeoff-third/svs-src
SVS_COMMIT := $(shell awk '$$1=="svs"{print $$2}' PIN)
CXX ?= g++
ARCH ?= $(if $(filter x86_64,$(shell uname -m)),-march=x86-64-v3)
INC := -I$(SVS_ROOT)/svs/include -I$(SVS_ROOT)/eve/include -I$(SVS_ROOT)/robin-map/include -I$(SVS_ROOT)/fmt/include -I$(SVS_ROOT)/spdlog/include -I$(SVS_ROOT)/tomlplusplus/include
DEF := -DFMT_HEADER_ONLY=1 -DSPDLOG_HEADER_ONLY -DSPDLOG_FMT_EXTERNAL -DSVS_ENABLE_NUMA=0 -DSVS_ENABLE_IVF=0 -DSVS_INITIALIZE_LOGGER=0 -DSVS_CHECK_BOUNDS=0 \
       -DSVS_VERSION_MAJOR=0 -DSVS_VERSION_MINOR=6 -DSVS_VERSION_PATCH=0 -DSVS_COMMIT='"$(SVS_COMMIT)"'
CXXFLAGS ?= -O3 -DNDEBUG -std=c++20 -fPIC -w
KERNELS := build/avx2.o build/avx512.o

all: build/libbk_svs.so build/libbk_svs_plain.so

# check-pin is phony, so `make` always checks the commits
.PHONY: all check-pin clean
check-pin:
	@test -f $(SVS_ROOT)/svs/include/svs/orchestrators/dynamic_vamana.h || { echo "run fetch.sh first (SVS_ROOT=$(SVS_ROOT))" >&2; exit 1; }
	@awk '$$1!="" && $$1!~/^#/{print $$1, $$2}' PIN | while read -r n c; do test "$$(git -C $(SVS_ROOT)/$$n rev-parse HEAD)" = "$$c" || { echo "$$n is not at the pinned commit $$c" >&2; exit 1; }; done

build/avx2.o: PIN check-pin
	mkdir -p build
	$(CXX) $(CXXFLAGS) -march=haswell -mtune=haswell $(INC) $(DEF) -c $(SVS_ROOT)/svs/include/svs/multi-arch/x86/avx2.cpp -o $@
build/avx512.o: PIN check-pin
	mkdir -p build
	$(CXX) $(CXXFLAGS) -march=cascadelake -mtune=cascadelake $(INC) $(DEF) -c $(SVS_ROOT)/svs/include/svs/multi-arch/x86/avx512.cpp -o $@
build/libbk_svs.so: adapter.cpp ../../include/bakeoff.h PIN $(KERNELS) check-pin
	$(CXX) $(CXXFLAGS) $(ARCH) -DSVS_ADAPTER_PLAIN=0 $(INC) $(DEF) -shared -o $@ adapter.cpp $(KERNELS) -pthread
build/libbk_svs_plain.so: adapter.cpp ../../include/bakeoff.h PIN $(KERNELS) check-pin
	$(CXX) $(CXXFLAGS) $(ARCH) -DSVS_ADAPTER_PLAIN=1 $(INC) $(DEF) -shared -o $@ adapter.cpp $(KERNELS) -pthread

clean:
	rm -rf build
