// The CPU features this adapter was compiled for, as the capabilities keys "cpu_features" (read by ../check-cpu.sh). The macro is a piece
// of JSON that ends without a comma.
#pragma once

#if defined(__x86_64__)
#define BK_ARCH "\"x86_64\""
#elif defined(__aarch64__)
#define BK_ARCH "\"aarch64\""
#else
#define BK_ARCH "\"other\""
#endif
#ifdef __AVX2__
#define BK_F_AVX2 ",\"avx2\""
#else
#define BK_F_AVX2 ""
#endif
#ifdef __FMA__
#define BK_F_FMA ",\"fma\""
#else
#define BK_F_FMA ""
#endif
#ifdef __AVXVNNI__
#define BK_F_AVXVNNI ",\"avxvnni\""
#else
#define BK_F_AVXVNNI ""
#endif
#ifdef __AVX512F__
#define BK_F_AVX512F ",\"avx512f\""
#else
#define BK_F_AVX512F ""
#endif
#ifdef __AVX512VNNI__
#define BK_F_AVX512VNNI ",\"avx512vnni\""
#else
#define BK_F_AVX512VNNI ""
#endif
#define BK_CPU_FEATURES_JSON "\"cpu_features\":[" BK_ARCH BK_F_AVX2 BK_F_FMA BK_F_AVXVNNI BK_F_AVX512F BK_F_AVX512VNNI "]"
