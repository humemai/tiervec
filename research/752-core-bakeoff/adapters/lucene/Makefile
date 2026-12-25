# Lucene adapter for the core bake-off (tiervec#752). `bash fetch.sh` once (JDK and jar, pinned), then `make` builds build/libbk_lucene.so and
# build/jars/ (the shim jar and the Lucene jar, found by the library through dladdr). The C half is ../jvm-bridge/bridge.c, shared with other JVM adapters.
LUCENE_DIR ?= $(HOME)/build-scratch/bakeoff-third/lucene
JAVA_HOME_ ?= $(LUCENE_DIR)/jdk
include PIN
LUCENE_JAR := $(LUCENE_DIR)/jars/lucene-core-$(LUCENE_VERSION).jar
CC ?= gcc
MARCH := $(if $(filter x86_64,$(shell uname -m)),-march=x86-64-v3)
CFLAGS ?= -O2 $(MARCH) -fPIC -Wall -Wextra -Wno-unused-parameter -std=gnu11
JAVA_SRC := $(wildcard src/humemai/bakeoff/lucene/*.java)

all: build/libbk_lucene.so build/jars/bk-lucene.jar build/jars/lucene-core-$(LUCENE_VERSION).jar

.PHONY: all check clean
check:
	@test -f $(LUCENE_JAR) || { echo "run fetch.sh first (LUCENE_DIR=$(LUCENE_DIR))" >&2; exit 1; }
	@echo "$(LUCENE_CORE_SHA1)  $(LUCENE_JAR)" | sha1sum -c --quiet - || { echo "the Lucene jar is not the pinned one" >&2; exit 1; }
	@test -x $(JAVA_HOME_)/bin/javac || { echo "no JDK in $(JAVA_HOME_): run fetch.sh" >&2; exit 1; }

build/caps.h: caps.json
	mkdir -p build
	{ echo '#include "../../common/cpu.h"'; echo 'static const char BK_CAPS[] ='; sed '$$d; s/\\/\\\\/g; s/"/\\"/g; s/.*/"&\\n"/' caps.json; echo '"," BK_CPU_FEATURES_JSON "}";'; } > $@

build/libbk_lucene.so: ../jvm-bridge/bridge.c ../../include/bakeoff.h build/caps.h
	$(CC) $(CFLAGS) -shared -I$(JAVA_HOME_)/include -I$(JAVA_HOME_)/include/linux -Ibuild \
	  -DBK_SHIM_CLASS=humemai/bakeoff/lucene/BkLucene -DBK_ENV_PREFIX='"BK_LUCENE"' -DBK_DEFAULT_JAVA_HOME='"$(JAVA_HOME_)"' -DBK_CAPS_HEADER='"caps.h"' \
	  -o $@ ../jvm-bridge/bridge.c -ldl -lpthread -lm

build/jars/bk-lucene.jar: check $(JAVA_SRC)
	rm -rf build/classes && mkdir -p build/classes build/jars
	$(JAVA_HOME_)/bin/javac --release 21 -Xlint:-options -cp $(LUCENE_JAR) -d build/classes $(JAVA_SRC)
	$(JAVA_HOME_)/bin/jar cf $@ -C build/classes .

build/jars/lucene-core-$(LUCENE_VERSION).jar: check
	mkdir -p build/jars && cp $(LUCENE_JAR) $@

clean:
	rm -rf build
