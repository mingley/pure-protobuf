// Linux-only global C++ allocation counter for the calling thread.
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <dlfcn.h>
#include <new>

#include "google/protobuf/arena.h"

namespace {
struct Counts {
    std::uint64_t requests, bytes, frees;
    std::size_t largest;
    void* caller;
};
thread_local Counts counts;
thread_local bool active;

void* allocate(std::size_t size, std::size_t alignment, void* caller) {
    for (;;) {
        void* p = nullptr;
        const auto actual = size ? size : 1;
        if (alignment <= alignof(std::max_align_t)) p = std::malloc(actual);
        else if (posix_memalign(&p, alignment, actual) != 0) p = nullptr;
        if (p) {
            if (active) {
                ++counts.requests;
                counts.bytes += size;
                if (size > counts.largest) {
                    counts.largest = size;
                    counts.caller = caller;
                }
            }
            return p;
        }
        if (auto handler = std::get_new_handler()) handler();
        else throw std::bad_alloc();
    }
}

void* allocate_nothrow(std::size_t size, std::size_t alignment, void* caller) noexcept {
    try { return allocate(size, alignment, caller); }
    catch (...) { return nullptr; }
}

void release(void* p) noexcept {
    if (active && p) ++counts.frees;
    std::free(p);
}
}

#define CALLER __builtin_extract_return_addr(__builtin_return_address(0))
#define REPLACE_NEW(OP) \
void* operator OP(std::size_t n) { return allocate(n, alignof(std::max_align_t), CALLER); } \
void* operator OP(std::size_t n, std::align_val_t a) { return allocate(n, static_cast<std::size_t>(a), CALLER); } \
void* operator OP(std::size_t n, const std::nothrow_t&) noexcept { return allocate_nothrow(n, alignof(std::max_align_t), CALLER); } \
void* operator OP(std::size_t n, std::align_val_t a, const std::nothrow_t&) noexcept { return allocate_nothrow(n, static_cast<std::size_t>(a), CALLER); }
#define REPLACE_DELETE(OP) \
void operator OP(void* p) noexcept { release(p); } \
void operator OP(void* p, std::size_t) noexcept { release(p); } \
void operator OP(void* p, std::align_val_t) noexcept { release(p); } \
void operator OP(void* p, std::size_t, std::align_val_t) noexcept { release(p); } \
void operator OP(void* p, const std::nothrow_t&) noexcept { release(p); } \
void operator OP(void* p, std::align_val_t, const std::nothrow_t&) noexcept { release(p); }

REPLACE_NEW(new)
REPLACE_NEW(new[])
REPLACE_DELETE(delete)
REPLACE_DELETE(delete[])

void start_counts() {
    if (active) std::abort();
    counts = {};
    active = true;
}

void print_counts() {
    active = false;
    std::printf("%llu,%llu,%llu\n", static_cast<unsigned long long>(counts.requests),
                static_cast<unsigned long long>(counts.bytes),
                static_cast<unsigned long long>(counts.frees));
}

int meter_sentinel() {
    start_counts();
    void* aligned = ::operator new[](73, std::align_val_t{64}, std::nothrow);
    if (!aligned || reinterpret_cast<std::uintptr_t>(aligned) % 64 != 0) return 1;
    ::operator delete[](aligned, std::align_val_t{64}, std::nothrow);
    active = false;
    if (counts.requests != 1 || counts.bytes != 73 || counts.frees != 1) return 1;
    start_counts();
    {
        google::protobuf::Arena arena;
        void* p = arena.AllocateAligned(65536);
        asm volatile("" : : "r"(p) : "memory");
    }
    active = false;
    Dl_info origin{};
    if (!dladdr(counts.caller, &origin) || !origin.dli_fname ||
        !std::strstr(origin.dli_fname, "libprotobuf.so") ||
        counts.largest < 65536 || counts.frees != counts.requests) return 1;
    std::printf("aligned request 73 bytes verified; largest arena allocation %zu bytes from %s; ",
                counts.largest, origin.dli_fname);
    print_counts();
    return 0;
}
