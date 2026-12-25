/*
 * jvm-bridge: the C half of every JVM adapter of the core bake-off (humemai/tiervec#752).
 *
 * It exports the whole bk_* interface of include/bakeoff.h and forwards each call, over JNI, to ONE static Java method of a "shim" class. An adapter
 * for a Java library is this file compiled with three macros plus a shim class (see README.md in this folder); nothing here knows about Lucene,
 * JVector or any other library.
 *
 *   -DBK_SHIM_CLASS="humemai/bakeoff/lucene/BkLucene"   the JNI name of the shim class (slashes)
 *   -DBK_ENV_PREFIX="BK_LUCENE"                          prefix of the environment variables below
 *   -DBK_DEFAULT_JAVA_HOME="/path/to/jdk"                the JDK used when no environment variable names one
 *   -DBK_CAPS_HEADER="caps.h"                            a header that defines `static const char BK_CAPS[]` (the adapter's static capabilities
 *                                                        JSON; the Makefile makes it from caps.json), so the JVM is not needed to answer
 *                                                        bk_capabilities and its options can still come from the first bk_open
 *
 * One JVM per process: it is created on the first bk_open or bk_load and never destroyed (a JVM cannot be created again after DestroyJavaVM), under a
 * mutex; two handles are two objects in the one JVM. The JVM options are fixed for the run and come from the FIRST open:
 *   -Xms = -Xmx = params.heap_mb (default 4096), one collector (params.gc = "g1" (default) or "parallel"),
 *   -XX:ActiveProcessorCount = threads of the first open, --add-modules jdk.incubator.vector (the Panama vector kernels of Java libraries),
 *   --enable-native-access=ALL-UNNAMED (memory-mapped files), -Xrs (the JVM leaves SIGINT, SIGTERM and SIGHUP to the driver),
 *   -Djava.class.path = every *.jar in the directory "jars" beside the adapter .so (found with dladdr).
 * ${PREFIX}_JVM_OPTS (a space separated list) replaces the heap, collector and processor options when set. ${PREFIX}_JAVA_HOME or JAVA_HOME names the JDK
 * (its lib/server/libjvm.so is loaded with dlopen). The shim reports the options actually used in its bk_stats.
 *
 * The Java side is called through static methods only (the contract is in README.md): every method returns an int that is BK_OK, a negative BK_E_*,
 * or (search, maintain) a count. A Java exception that escapes a shim method is cleared here and becomes BK_E_INTERNAL with its text in bk_last_error.
 * Native pointers of the caller (vectors, ids, queries, result arrays) are wrapped with NewDirectByteBuffer, so no copy is made at this boundary.
 */
#define _GNU_SOURCE
#include <dirent.h>
#include <dlfcn.h>
#include <jni.h>
#include <math.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../../include/bakeoff.h"
#include BK_CAPS_HEADER

#ifndef BK_SHIM_CLASS
#error "define BK_SHIM_CLASS, BK_ENV_PREFIX and BK_DEFAULT_JAVA_HOME (see the header of bridge.c)"
#endif

#define STR2(x) #x
#define STR(x) STR2(x)
#define ENV(name) BK_ENV_PREFIX "_" name

#define ERRLEN 2048
#define BUILD_CHUNK_ROWS 4096u /* rows handed to the shim per call; keeps every direct buffer below 2 GiB */

struct bk_index {
    jlong jh; /* the shim's handle */
    uint32_t dim;
    char err[ERRLEN];
};

static JavaVM* g_vm = NULL;
static pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;
static char g_start_err[ERRLEN];
static jclass g_cls;
static jmethodID m_lasterr, m_open, m_load, m_build_begin, m_build_chunk, m_build_end, m_add, m_update, m_remove, m_search, m_maintain,
    m_stats, m_save, m_close;
static pthread_key_t g_key;
static pthread_once_t g_key_once = PTHREAD_ONCE_INIT;
static __thread char t_open_err[ERRLEN]; /* bk_last_error(NULL) */

static void detach_at_exit(void* env) {
    if (env && g_vm) (*g_vm)->DetachCurrentThread(g_vm);
}
static void make_key(void) { pthread_key_create(&g_key, detach_at_exit); }

static void set_err(char* dst, const char* msg) {
    snprintf(dst, ERRLEN, "%s", msg ? msg : "");
}

/* The calling thread's JNIEnv: attached on first use, detached when the thread ends. */
static JNIEnv* env_of(void) {
    JNIEnv* e = NULL;
    if (!g_vm) return NULL;
    if ((*g_vm)->GetEnv(g_vm, (void**)&e, JNI_VERSION_10) == JNI_OK) return e;
    pthread_once(&g_key_once, make_key);
    if ((*g_vm)->AttachCurrentThread(g_vm, (void**)&e, NULL) != JNI_OK) return NULL;
    pthread_setspecific(g_key, e); /* any non-NULL value: the destructor detaches */
    return e;
}

/* Copies the text of the pending exception (if any) into dst, clears it, returns 1 if there was one. */
static int take_exception(JNIEnv* e, char* dst) {
    if (!(*e)->ExceptionCheck(e)) return 0;
    jthrowable t = (*e)->ExceptionOccurred(e);
    (*e)->ExceptionClear(e);
    snprintf(dst, ERRLEN, "java exception");
    if (t) {
        jclass tc = (*e)->FindClass(e, "java/lang/Throwable");
        jmethodID ts = tc ? (*e)->GetMethodID(e, tc, "toString", "()Ljava/lang/String;") : NULL;
        if (ts) {
            jstring s = (jstring)(*e)->CallObjectMethod(e, t, ts);
            if ((*e)->ExceptionCheck(e)) (*e)->ExceptionClear(e);
            else if (s) {
                const char* u = (*e)->GetStringUTFChars(e, s, NULL);
                if (u) { snprintf(dst, ERRLEN, "%s", u); (*e)->ReleaseStringUTFChars(e, s, u); }
                (*e)->DeleteLocalRef(e, s);
            }
        }
        if (tc) (*e)->DeleteLocalRef(e, tc);
        (*e)->DeleteLocalRef(e, t);
    }
    return 1;
}

static void copy_jstring(JNIEnv* e, jstring s, char* dst) {
    dst[0] = 0;
    if (!s) return;
    const char* u = (*e)->GetStringUTFChars(e, s, NULL);
    if (u) { snprintf(dst, ERRLEN, "%s", u); (*e)->ReleaseStringUTFChars(e, s, u); }
}

/* After a call that returned rc < 0: fetch the shim's message for the handle. */
static void fetch_err(JNIEnv* e, struct bk_index* h) {
    jstring s = (jstring)(*e)->CallStaticObjectMethod(e, g_cls, m_lasterr, h->jh);
    if ((*e)->ExceptionCheck(e)) { (*e)->ExceptionClear(e); return; }
    copy_jstring(e, s, h->err);
    if (s) (*e)->DeleteLocalRef(e, s);
}

/* Finishes a call on a handle: exception -> BK_E_INTERNAL; rc < 0 -> message. */
static int finish(JNIEnv* e, struct bk_index* h, jint rc) {
    if (take_exception(e, h->err)) return BK_E_INTERNAL;
    if (rc < 0) fetch_err(e, h);
    else h->err[0] = 0;
    return rc;
}

static long json_long(const char* json, const char* key, long dflt) {
    if (!json) return dflt;
    char pat[64];
    snprintf(pat, sizeof pat, "\"%s\"", key);
    const char* p = strstr(json, pat);
    if (!p) return dflt;
    p = strchr(p + strlen(pat), ':');
    if (!p) return dflt;
    char* end;
    long v = strtol(p + 1, &end, 10);
    return end == p + 1 ? dflt : v;
}
static int json_str(const char* json, const char* key, char* out, size_t cap) {
    if (!json) return 0;
    char pat[64];
    snprintf(pat, sizeof pat, "\"%s\"", key);
    const char* p = strstr(json, pat);
    if (!p) return 0;
    p = strchr(p + strlen(pat), ':');
    if (!p) return 0;
    p = strchr(p, '"');
    if (!p) return 0;
    const char* q = strchr(p + 1, '"');
    if (!q || (size_t)(q - p - 1) >= cap) return 0;
    memcpy(out, p + 1, q - p - 1);
    out[q - p - 1] = 0;
    return 1;
}

static int build_classpath(char* out, size_t cap) {
    Dl_info info;
    if (!dladdr((void*)&bk_abi_version, &info) || !info.dli_fname) return -1;
    char dir[1024];
    snprintf(dir, sizeof dir, "%s", info.dli_fname);
    char* slash = strrchr(dir, '/');
    if (slash) *slash = 0; else snprintf(dir, sizeof dir, ".");
    char jars[1100];
    snprintf(jars, sizeof jars, "%s/jars", dir);
    DIR* d = opendir(jars);
    if (!d) return -1;
    size_t used = 0;
    out[0] = 0;
    struct dirent* de;
    while ((de = readdir(d))) {
        size_t n = strlen(de->d_name);
        if (n < 5 || strcmp(de->d_name + n - 4, ".jar") != 0) continue;
        int w = snprintf(out + used, cap - used, "%s%s/%s", used ? ":" : "", jars, de->d_name);
        if (w < 0 || (size_t)w >= cap - used) { closedir(d); return -1; }
        used += (size_t)w;
    }
    closedir(d);
    return used ? 0 : -1;
}

#define NEED(var, call) do { var = (call); if (!(var)) { snprintf(g_start_err, ERRLEN, "shim " STR(BK_SHIM_CLASS) ": missing " #var); return -1; } } while (0)

/* Starts the JVM once. Returns 0 on success. Called with g_mu held. */
static int start_jvm(const char* params, uint32_t threads) {
    if (g_vm) return 0;
    if (g_start_err[0]) return -1; /* an earlier start failed: a JVM cannot be created again in this process */
    const char* home = getenv(ENV("JAVA_HOME"));
    if (!home || !*home) home = getenv("JAVA_HOME");
    if (!home || !*home) home = BK_DEFAULT_JAVA_HOME;
    char so[1200];
    snprintf(so, sizeof so, "%s/lib/server/libjvm.so", home);
    void* lib = dlopen(so, RTLD_NOW | RTLD_GLOBAL);
    if (!lib) { snprintf(g_start_err, ERRLEN, "dlopen %.1200s: %.700s", so, dlerror()); return -1; }
    jint (*create)(JavaVM**, void**, void*) = (jint(*)(JavaVM**, void**, void*))dlsym(lib, "JNI_CreateJavaVM");
    if (!create) { snprintf(g_start_err, ERRLEN, "no JNI_CreateJavaVM in %s", so); return -1; }
    static char cp[8192], cpopt[8300];
    const char* cpenv = getenv(ENV("CLASSPATH"));
    if (cpenv && *cpenv) snprintf(cp, sizeof cp, "%s", cpenv);
    else if (build_classpath(cp, sizeof cp) != 0) { snprintf(g_start_err, ERRLEN, "no jars directory beside the adapter library (set " ENV("CLASSPATH") ")"); return -1; }
    snprintf(cpopt, sizeof cpopt, "-Djava.class.path=%s", cp);

    long heap = json_long(params, "heap_mb", 4096);
    if (heap < 64) heap = 64;
    char gc[32] = "g1";
    json_str(params, "gc", gc, sizeof gc);
    static char xms[48], xmx[48], procs[64];
    snprintf(xms, sizeof xms, "-Xms%ldm", heap);
    snprintf(xmx, sizeof xmx, "-Xmx%ldm", heap);
    snprintf(procs, sizeof procs, "-XX:ActiveProcessorCount=%u", threads ? threads : 1u);
    JavaVMOption opts[32];
    int n = 0;
    opts[n++].optionString = cpopt;
    opts[n++].optionString = "--add-modules=jdk.incubator.vector";
    opts[n++].optionString = "--enable-native-access=ALL-UNNAMED";
    opts[n++].optionString = "-Xrs";
    opts[n++].optionString = "-XX:-UsePerfData";
#if defined(__x86_64__)
    opts[n++].optionString = "-XX:UseAVX=2"; /* the CPU level of every candidate (x86-64-v3) */
#endif
    static char extra[2048];
    const char* o = getenv(ENV("JVM_OPTS"));
    if (o && *o) {
        snprintf(extra, sizeof extra, "%s", o);
        for (char* tok = strtok(extra, " "); tok && n < 31; tok = strtok(NULL, " ")) opts[n++].optionString = tok;
    } else {
        opts[n++].optionString = xms;
        opts[n++].optionString = xmx;
        opts[n++].optionString = procs;
        opts[n++].optionString = strcmp(gc, "parallel") == 0 ? "-XX:+UseParallelGC" : "-XX:+UseG1GC";
    }
    JavaVMInitArgs args = {.version = JNI_VERSION_10, .nOptions = n, .options = opts, .ignoreUnrecognized = JNI_FALSE};
    JavaVM* vm = NULL;
    JNIEnv* e = NULL;
    jint rc = create(&vm, (void**)&e, &args);
    if (rc != JNI_OK) { snprintf(g_start_err, ERRLEN, "JNI_CreateJavaVM failed (%d); options: %.1000s %s", rc, cpopt, xmx); return -1; }
    jclass c = (*e)->FindClass(e, STR(BK_SHIM_CLASS));
    if (!c) {
        take_exception(e, g_start_err);
        char tmp[ERRLEN];
        snprintf(tmp, sizeof tmp, "shim class " STR(BK_SHIM_CLASS) " not found: %.1500s", g_start_err);
        snprintf(g_start_err, ERRLEN, "%s", tmp);
        (*vm)->DetachCurrentThread(vm); /* the JVM stays alive; this thread's attachment is not kept */
        return -1;
    }
    g_cls = (*e)->NewGlobalRef(e, c);
#define M(var, name, sig) NEED(var, (*e)->GetStaticMethodID(e, g_cls, name, sig))
    M(m_lasterr, "lastError", "(J)Ljava/lang/String;");
    M(m_open, "open", "(IILjava/lang/String;I[J[Ljava/lang/String;)I");
    M(m_load, "load", "(Ljava/lang/String;IILjava/lang/String;I[J[Ljava/lang/String;)I");
    M(m_build_begin, "buildBegin", "(JJ)I");
    M(m_build_chunk, "buildChunk", "(JILjava/nio/ByteBuffer;Ljava/nio/ByteBuffer;)I");
    M(m_build_end, "buildEnd", "(J)I");
    M(m_add, "add", "(JJLjava/nio/ByteBuffer;)I");
    M(m_update, "update", "(JJLjava/nio/ByteBuffer;)I");
    M(m_remove, "remove", "(JJ)I");
    M(m_search, "search", "(JLjava/nio/ByteBuffer;IDLjava/nio/ByteBuffer;Ljava/nio/ByteBuffer;)I");
    M(m_maintain, "maintain", "(JJ)I");
    M(m_stats, "stats", "(J)Ljava/lang/String;");
    M(m_save, "save", "(JLjava/lang/String;)I");
    M(m_close, "close", "(J)I");
#undef M
    /* the creating thread stays attached (it is the JVM's first thread); GetEnv finds it from now on */
    g_vm = vm;
    return 0;
}

uint32_t bk_abi_version(void) { return BK_ABI_VERSION; }


const char* bk_capabilities(void) { return BK_CAPS; }

static int open_common(const char* path, uint32_t dim, int metric, const char* params, uint32_t threads, bk_index** out) {
    t_open_err[0] = 0;
    if (!out) { set_err(t_open_err, "out is NULL"); return BK_E_ARG; }
    *out = NULL;
    if (dim == 0 || (metric != BK_METRIC_L2 && metric != BK_METRIC_COSINE) || threads == 0) {
        set_err(t_open_err, "dim 0, unknown metric or zero threads");
        return BK_E_ARG;
    }
    if (!params || !*params) params = "{}";
    pthread_mutex_lock(&g_mu);
    int sr = start_jvm(params, threads);
    pthread_mutex_unlock(&g_mu);
    if (sr != 0) { set_err(t_open_err, g_start_err); return BK_E_INTERNAL; }
    JNIEnv* e = env_of();
    if (!e) { set_err(t_open_err, "cannot attach the thread to the JVM"); return BK_E_INTERNAL; }
    jlongArray ho = (*e)->NewLongArray(e, 1);
    jobjectArray eo = (*e)->NewObjectArray(e, 1, (*e)->FindClass(e, "java/lang/String"), NULL);
    jstring jp = (*e)->NewStringUTF(e, params);
    jint rc;
    if (path) {
        jstring jpath = (*e)->NewStringUTF(e, path);
        rc = (*e)->CallStaticIntMethod(e, g_cls, m_load, jpath, (jint)dim, (jint)metric, jp, (jint)threads, ho, eo);
        (*e)->DeleteLocalRef(e, jpath);
    } else {
        rc = (*e)->CallStaticIntMethod(e, g_cls, m_open, (jint)dim, (jint)metric, jp, (jint)threads, ho, eo);
    }
    (*e)->DeleteLocalRef(e, jp);
    if (take_exception(e, t_open_err)) rc = BK_E_INTERNAL;
    else if (rc < 0) {
        jstring s = (jstring)(*e)->GetObjectArrayElement(e, eo, 0);
        copy_jstring(e, s, t_open_err);
        if (s) (*e)->DeleteLocalRef(e, s);
    }
    if (rc == BK_OK) {
        jlong jh = 0;
        (*e)->GetLongArrayRegion(e, ho, 0, 1, &jh);
        struct bk_index* h = calloc(1, sizeof *h);
        if (!h) { (*e)->CallStaticIntMethod(e, g_cls, m_close, jh); (*e)->ExceptionClear(e); rc = BK_E_INTERNAL; set_err(t_open_err, "out of memory"); }
        else { h->jh = jh; h->dim = dim; *out = h; }
    }
    (*e)->DeleteLocalRef(e, ho);
    (*e)->DeleteLocalRef(e, eo);
    return rc;
}

int bk_open(uint32_t dim, int metric, const char* params_json, uint32_t threads, bk_index** out) {
    return open_common(NULL, dim, metric, params_json, threads, out);
}
int bk_load(const char* path, uint32_t dim, int metric, const char* params_json, uint32_t threads, bk_index** out) {
    if (!path) { t_open_err[0] = 0; set_err(t_open_err, "path is NULL"); if (out) *out = NULL; return BK_E_ARG; }
    return open_common(path, dim, metric, params_json, threads, out);
}

#define ENTER(h)                                              \
    if (!(h)) return BK_E_ARG;                                \
    JNIEnv* e = env_of();                                     \
    if (!e) { set_err((h)->err, "cannot attach the thread to the JVM"); return BK_E_INTERNAL; }

static jobject wrap(JNIEnv* e, const void* p, size_t bytes) { return (*e)->NewDirectByteBuffer(e, (void*)p, (jlong)bytes); }

int bk_build(bk_index* h, uint64_t n, const uint64_t* ids, const float* vectors) {
    ENTER(h)
    if (n > 0 && (!ids || !vectors)) { set_err(h->err, "ids or vectors is NULL"); return BK_E_ARG; }
    for (uint64_t i = 0; i < n; i++) if (ids[i] >> 63) { set_err(h->err, "an id is 2^63 or more"); return BK_E_ARG; }
    jint rc = (*e)->CallStaticIntMethod(e, g_cls, m_build_begin, h->jh, (jlong)n);
    if (rc != BK_OK || take_exception(e, h->err)) return finish(e, h, rc ? rc : BK_E_INTERNAL);
    for (uint64_t at = 0; at < n && rc == BK_OK; at += BUILD_CHUNK_ROWS) {
        uint32_t c = (uint32_t)(n - at < BUILD_CHUNK_ROWS ? n - at : BUILD_CHUNK_ROWS);
        jobject bi = wrap(e, ids + at, (size_t)c * 8);
        jobject bv = wrap(e, vectors + at * h->dim, (size_t)c * h->dim * 4);
        rc = (*e)->CallStaticIntMethod(e, g_cls, m_build_chunk, h->jh, (jint)c, bi, bv);
        (*e)->DeleteLocalRef(e, bi);
        (*e)->DeleteLocalRef(e, bv);
        if ((*e)->ExceptionCheck(e)) return finish(e, h, BK_E_INTERNAL);
    }
    if (rc != BK_OK) return finish(e, h, rc);
    rc = (*e)->CallStaticIntMethod(e, g_cls, m_build_end, h->jh);
    return finish(e, h, rc);
}

static int one_vec(jmethodID m, bk_index* h, uint64_t id, const float* v) {
    ENTER(h)
    if (!v) { set_err(h->err, "vector is NULL"); return BK_E_ARG; }
    if (id >> 63) { set_err(h->err, "id is 2^63 or more"); return BK_E_ARG; }
    jobject b = wrap(e, v, (size_t)h->dim * 4);
    jint rc = (*e)->CallStaticIntMethod(e, g_cls, m, h->jh, (jlong)id, b);
    (*e)->DeleteLocalRef(e, b);
    return finish(e, h, rc);
}
int bk_add(bk_index* h, uint64_t id, const float* vector) { return one_vec(m_add, h, id, vector); }
int bk_update(bk_index* h, uint64_t id, const float* vector) { return one_vec(m_update, h, id, vector); }

int bk_remove(bk_index* h, uint64_t id) {
    ENTER(h)
    if (id >> 63) { set_err(h->err, "id is 2^63 or more"); return BK_E_ARG; }
    jint rc = (*e)->CallStaticIntMethod(e, g_cls, m_remove, h->jh, (jlong)id);
    return finish(e, h, rc);
}

int bk_search(bk_index* h, const float* query, uint32_t k, double effort, uint64_t* out_ids, float* out_distances, uint32_t* out_n) {
    ENTER(h)
    if (!query || !out_ids || !out_distances || !out_n) { set_err(h->err, "a pointer argument is NULL"); return BK_E_ARG; }
    if (k == 0 || k > (1u << 27) || isnan(effort)) { set_err(h->err, "k is 0 or too large, or effort is NaN"); return BK_E_ARG; }
    *out_n = 0;
    jobject bq = wrap(e, query, (size_t)h->dim * 4);
    jobject bi = wrap(e, out_ids, (size_t)k * 8);
    jobject bd = wrap(e, out_distances, (size_t)k * 4);
    jint rc = (*e)->CallStaticIntMethod(e, g_cls, m_search, h->jh, bq, (jint)k, (jdouble)effort, bi, bd);
    (*e)->DeleteLocalRef(e, bq);
    (*e)->DeleteLocalRef(e, bi);
    (*e)->DeleteLocalRef(e, bd);
    int r = finish(e, h, rc);
    if (r >= 0) { *out_n = (uint32_t)r; return BK_OK; }
    return r;
}

int bk_maintain(bk_index* h, uint64_t budget_us, uint32_t* did_work) {
    ENTER(h)
    if (!did_work) { set_err(h->err, "did_work is NULL"); return BK_E_ARG; }
    *did_work = 0;
    jint rc = (*e)->CallStaticIntMethod(e, g_cls, m_maintain, h->jh, (jlong)budget_us);
    int r = finish(e, h, rc);
    if (r >= 0) { *did_work = (uint32_t)(r ? 1 : 0); return BK_OK; }
    return r;
}

int bk_stats(bk_index* h, char* buf, size_t cap, size_t* needed) {
    ENTER(h)
    jstring s = (jstring)(*e)->CallStaticObjectMethod(e, g_cls, m_stats, h->jh);
    if (take_exception(e, h->err)) return BK_E_INTERNAL;
    if (!s) { set_err(h->err, "stats returned null"); return BK_E_INTERNAL; }
    jsize len = (*e)->GetStringUTFLength(e, s);
    size_t need = (size_t)len + 1;
    if (needed) *needed = need;
    int rc = BK_OK;
    if (!buf || cap < need) {
        set_err(h->err, "stats buffer too small");
        rc = BK_E_ARG;
    } else {
        (*e)->GetStringUTFRegion(e, s, 0, (*e)->GetStringLength(e, s), buf);
        buf[len] = 0;
    }
    (*e)->DeleteLocalRef(e, s);
    return rc;
}

int bk_save(bk_index* h, const char* path) {
    ENTER(h)
    if (!path) { set_err(h->err, "path is NULL"); return BK_E_ARG; }
    jstring jp = (*e)->NewStringUTF(e, path);
    jint rc = (*e)->CallStaticIntMethod(e, g_cls, m_save, h->jh, jp);
    (*e)->DeleteLocalRef(e, jp);
    return finish(e, h, rc);
}

const char* bk_last_error(bk_index* h) { return h ? h->err : t_open_err; }

int bk_close(bk_index* h) {
    if (!h) return BK_OK;
    JNIEnv* e = env_of();
    if (e) {
        (*e)->CallStaticIntMethod(e, g_cls, m_close, h->jh);
        if ((*e)->ExceptionCheck(e)) (*e)->ExceptionClear(e);
    }
    free(h);
    return BK_OK;
}
