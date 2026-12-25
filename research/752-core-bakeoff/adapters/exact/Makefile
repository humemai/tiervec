# The exact float32 scan, the baseline of the small-memories test (humemai/tiervec#331): no third-party library, so no fetch step.
CXX ?= g++
# the same level for every candidate (humemai/tiervec#752); ARM keeps the default
MARCH := $(if $(filter x86_64,$(shell uname -m)),-march=x86-64-v3)
CXXFLAGS ?= -O3 $(MARCH) -std=c++20 -fPIC -fopenmp-simd -Wall -Wextra

all: build/libbk_exact.so
.PHONY: all

build/libbk_exact.so: adapter.cpp Makefile ../common/cpu.h ../../include/bakeoff.h
	mkdir -p build
	@echo 'flags exact adapter: $(CXX) $(filter -O% -m% -std=%,$(CXXFLAGS))'
	$(CXX) $(CXXFLAGS) -shared -o $@ adapter.cpp
