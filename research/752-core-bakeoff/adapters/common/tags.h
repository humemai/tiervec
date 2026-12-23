// The owner tag of each id, for the optional filtered search of bakeoff.h. The driver's ids are small, so the tags are an array that the
// library's filter reads once per row it looks at; an id of 2^26 and above goes into a map. An id that was never set has tag 0.
#pragma once
#include <cstdint>
#include <unordered_map>
#include <vector>

namespace bk_common {

class Tags {
 public:
  uint32_t get(uint64_t id) const {
    if (id < kDense) return id < dense_.size() ? dense_[id] : 0;
    auto it = sparse_.find(id);
    return it == sparse_.end() ? 0 : it->second;
  }
  void set(uint64_t id, uint32_t tag) {
    if (id >= kDense) {
      sparse_[id] = tag;
      return;
    }
    if (id >= dense_.size()) {
      if (tag == 0) return;
      dense_.resize(id + 1, 0);
    }
    dense_[id] = tag;
  }

 private:
  static constexpr uint64_t kDense = 1ULL << 26;
  std::vector<uint32_t> dense_;
  std::unordered_map<uint64_t, uint32_t> sparse_;
};

}  // namespace bk_common
