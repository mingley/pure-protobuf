#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <ctime>
#include <string>

#include "codec_cases.pb.h"
#include "google/protobuf/arena.h"

namespace {
uint64_t digest(const cases::Scalars& message) {
    uint64_t bits;
    double lat = message.lat();
    std::memcpy(&bits, &lat, sizeof bits);
    return static_cast<uint64_t>(message.id())
        ^ (static_cast<uint64_t>(message.seq()) << 8)
        ^ (static_cast<uint64_t>(message.ok()) << 16)
        ^ (static_cast<uint64_t>(message.status()) << 24)
        ^ static_cast<uint64_t>(message.ts()) ^ bits;
}
}

extern "C" bool verify_cpp(const uint8_t* bytes, int len) {
    google::protobuf::Arena arena;
    auto* m = google::protobuf::Arena::Create<cases::Scalars>(&arena);
    std::string encoded;
    const uint8_t bad[] = {0x31, 0x05};
    return m->GetArena() == &arena && m->ParseFromArray(bytes, len)
        && m->id() == 7 && m->seq() == 3 && m->ok() && m->status() == cases::STATUS_OK
        && m->ts() == 1700000000 && m->lat() == 1.5
        && m->SerializeToString(&encoded) && encoded.size() == static_cast<size_t>(len)
        && std::memcmp(encoded.data(), bytes, len) == 0
        && !m->ParseFromArray(bad, sizeof bad);
}

extern "C" uint64_t run_cpp(const uint8_t* bytes, int len, uint64_t n) {
    uint64_t sum = 0;
    for (uint64_t i = 0; i < n; ++i) {
        // Match Rust's black_box of the borrowed input slice.
        const uint8_t* input = bytes;
        int size = len;
        asm volatile("" : "+r"(input), "+r"(size) : : "memory");
        google::protobuf::Arena arena;
        auto* m = google::protobuf::Arena::Create<cases::Scalars>(&arena);
        if (!m->ParseFromArray(input, size)) std::abort();
        sum += digest(*m);
    }
    return sum;
}

extern "C" uint64_t clock_ns(int process_cpu) {
    timespec ts{};
    if (clock_gettime(process_cpu ? CLOCK_PROCESS_CPUTIME_ID : CLOCK_MONOTONIC, &ts) != 0) {
        std::abort();
    }
    return static_cast<uint64_t>(ts.tv_sec) * 1000000000 + ts.tv_nsec;
}
