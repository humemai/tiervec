# JVector adapter for the core bake-off (tiervec#752). `bash fetch.sh` once (JDK and jars, pinned), then `make` builds build/libbk_jvector.so and
# build/jars/ (the shim jar and the library jars, found by the library through dladdr). The C half is ../jvm-bridge/bridge.c, shared with other JVM adapters.
JVECTOR_DIR ?= $(HOME)/build-scratch/bakeoff-third/jvector
JAVA_HOME_ ?= $(JVECTOR_DIR)/jdk
CC ?= gcc
MARCH := $(if $(filter x86_64,$(shell uname -m)),-march=x86-64-v3)
CFLAGS ?= -O2 $(MARCH) -fPIC -Wall -Wextra -Wno-unused-parameter -std=gnu11
JAVA_SRC := $(wildcard src/humemai/bakeoff/jvector/*.java)

all: build/libbk_jvector.so build/jars/bk-jvector.jar

.PHONY: all check clean
# every jar of PIN is present with its pinned hash, and a JDK is there
check:
	@bash -c 'source ./PIN; for e in $$JARS; do r=$${e%:*}; echo "$${e##*:}  $(JVECTOR_DIR)/jars/$${r##*/}" | sha1sum -c --quiet - || { echo "run fetch.sh first (JVECTOR_DIR=$(JVECTOR_DIR))" >&2; exit 1; }; done'
	@test -x $(JAVA_HOME_)/bin/javac || { echo "no JDK in $(JAVA_HOME_): run fetch.sh" >&2; exit 1; }

build/caps.h: caps.json
	mkdir -p build
	{ echo '#include "../../common/cpu.h"'; echo 'static const char BK_CAPS[] ='; sed '$$d; s/\\/\\\\/g; s/"/\\"/g; s/.*/"&\\n"/' caps.json; echo '"," BK_CPU_FEATURES_JSON "}";'; } > $@

build/libbk_jvector.so: ../jvm-bridge/bridge.c ../../include/bakeoff.h build/caps.h
	$(CC) $(CFLAGS) -shared -I$(JAVA_HOME_)/include -I$(JAVA_HOME_)/include/linux -Ibuild \
	  -DBK_SHIM_CLASS=humemai/bakeoff/jvector/BkJvector -DBK_ENV_PREFIX='"BK_JVECTOR"' -DBK_DEFAULT_JAVA_HOME='"$(JAVA_HOME_)"' -DBK_CAPS_HEADER='"caps.h"' \
	  -o $@ ../jvm-bridge/bridge.c -ldl -lpthread -lm

build/jars/bk-jvector.jar: check $(JAVA_SRC)
	rm -rf build/classes build/jars && mkdir -p build/classes build/jars
	cp $(JVECTOR_DIR)/jars/*.jar build/jars/
	$(JAVA_HOME_)/bin/javac --release 22 -cp 'build/jars/*' -d build/classes $(JAVA_SRC)
	$(JAVA_HOME_)/bin/jar cf $@ -C build/classes .

clean:
	rm -rf build
