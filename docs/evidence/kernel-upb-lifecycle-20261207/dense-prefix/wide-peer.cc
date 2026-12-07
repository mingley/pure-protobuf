#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <fstream>
#include <iterator>
#include <string>
#include "wide.pb.h"

static uint64_t cpu_ns() {
  timespec t{};
  if (clock_gettime(CLOCK_PROCESS_CPUTIME_ID, &t) != 0) std::abort();
  return static_cast<uint64_t>(t.tv_sec) * 1000000000 + t.tv_nsec;
}

static uint64_t run(const std::string& wire, uint64_t count, unsigned shape) {
  uint64_t total = 0;
  for (uint64_t i = 0; i < count; ++i) {
    Wide message;
    asm volatile("" : : "r"(wire.data()) : "memory");
    if (!message.ParseFromArray(wire.data(), static_cast<int>(wire.size()))) std::abort();
    int32_t digest = message.id();
    if (shape == 2) {
      if (message.many_size() != 1) std::abort();
      digest += message.b() + message.many(0);
    } else if (shape == 1) {
      digest += message.n64();
    }
    total += digest;
  }
  if (total != count * (shape == 2 ? 11 : shape == 1 ? 8 : 1)) std::abort();
  return total;
}

int main(int argc, char** argv) {
  if (argc != 4) return 2;
  std::ifstream input(argv[1], std::ios::binary);
  if (!input) return 2;
  const std::string wire((std::istreambuf_iterator<char>(input)), std::istreambuf_iterator<char>());
  const std::string name = argv[2];
  const unsigned shape = name == "oneof" ? 2 : (name == "wide_unknown" || name == "wide_id") ? 0 : 1;
  const uint64_t n = std::strtoull(argv[3], nullptr, 10);
  run(wire, 1024, shape);
  const auto start = cpu_ns();
  const auto digest = run(wire, n, shape);
  const auto elapsed = cpu_ns() - start;
  std::printf("%llu,%llu,%llu\n", static_cast<unsigned long long>(n),
              static_cast<unsigned long long>(elapsed), static_cast<unsigned long long>(digest));
}
