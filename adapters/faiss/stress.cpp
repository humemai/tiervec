// Stress test of the graph rebuild (hnswflat, hnswsq), which the conformance test is too small to reach: writes, searches, and stats on one thread, bk_maintain on
// another. Checks: a live vector finds itself, no removed id comes back, the answers hold after save and load, a rebuild did happen, and a load with another index
// kind is refused. `make stress` builds it with ThreadSanitizer and with AddressSanitizer and runs both for each graph kind.
// Arguments: params, a path for the saved index (must not exist), metric (0 or 1), operations.
#include "bakeoff.h"
#include <atomic>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <random>
#include <string>
#include <thread>
#include <unordered_map>
#include <vector>
#define CK(c) do { if (!(c)) { std::printf("FAIL line %d: %s (%s)\n", __LINE__, #c, bk_last_error(h)); std::exit(1); } } while (0)
int main(int, char** a) {
  const uint32_t d = 32; const size_t n = 4000; std::mt19937_64 g(7); std::normal_distribution<float> N;
  auto vec = [&] { std::vector<float> v(d); for (auto& x : v) x = N(g); return v; };
  bk_index* h = nullptr; CK(bk_open(d, atoi(a[3]), a[1], 2, &h) == 0);
  std::unordered_map<uint64_t, std::vector<float>> live; std::vector<uint64_t> ids; std::vector<float> all;
  for (size_t i = 0; i < n; ++i) { auto v = vec(); ids.push_back(i); all.insert(all.end(), v.begin(), v.end()); live[i] = v; }
  CK(bk_build(h, n, ids.data(), all.data()) == 0);
  std::atomic<bool> stop{false}; std::atomic<uint64_t> worst{0};
  std::thread m([&] { while (!stop) { uint32_t did = 0; if (bk_maintain(h, 2000, &did)) { std::puts("maintain failed"); std::exit(1); } if (!did) std::this_thread::sleep_for(std::chrono::microseconds(200)); } });
  uint64_t next = n; size_t miss = 0, tries = 0; char buf[4096]; size_t need;
  auto pick = [&] { size_t j = g() % ids.size(); while (!live.count(ids[j])) j = g() % ids.size(); return ids[j]; };
  for (int op = 0; op < atoi(a[4]); ++op) {
    int w = g() % 10; auto t0 = std::chrono::steady_clock::now();
    if (w < 3) { auto v = vec(); CK(bk_add(h, next, v.data()) == 0); live[next] = v; ids.push_back(next++); }
    else if (w < 5) { auto id = pick(); CK(bk_remove(h, id) == 0); live.erase(id); }
    else if (w < 7) { auto id = pick(); auto v = vec(); CK(bk_remove(h, id) == 0); CK(bk_add(h, id, v.data()) == 0); live[id] = v; }
    else { auto id = pick(); uint64_t out[10]; float D[10]; uint32_t k; CK(bk_search(h, live[id].data(), 10, 200, out, D, &k) == 0); ++tries; bool f = false;
      for (uint32_t i = 0; i < k; ++i) { CK(live.count(out[i])); f |= out[i] == id; } miss += !f; }
    uint64_t us = std::chrono::duration_cast<std::chrono::microseconds>(std::chrono::steady_clock::now() - t0).count(); if (us > worst) worst = us;
    std::this_thread::sleep_for(std::chrono::microseconds(1500));
    if (op % 50 == 0) CK(bk_stats(h, buf, sizeof buf, &need) == 0);
  }
  stop = true; m.join(); CK(bk_stats(h, buf, sizeof buf, &need) == 0); std::printf("%s\n", buf);
  std::string p = a[2]; CK(bk_save(h, p.c_str()) == 0); bk_index* q = nullptr; CK(bk_load(p.c_str(), d, atoi(a[3]), a[1], 2, &q) == 0);
  for (auto& kv : live) { uint64_t out[10]; float D[10]; uint32_t k; CK(bk_search(q, kv.second.data(), 10, 200, out, D, &k) == 0); for (uint32_t i = 0; i < k; ++i) CK(live.count(out[i])); }
  bk_index* z = nullptr; int other = bk_load(p.c_str(), d, atoi(a[3]), "{\"index\":\"ivfflat\"}", 2, &z);
  const bool bad = miss * 100 > tries || std::strstr(buf, "\"rebuilds\":0,") || other == 0;
  std::printf("%s: misses %zu of %zu, live %zu, worst call %llu us, load with another index kind rc %d\n", bad ? "FAIL" : "PASS", miss, tries, live.size(), (unsigned long long)worst.load(), other);
  bk_close(h); bk_close(q); if (z) bk_close(z);
  return bad ? 1 : 0;
}
