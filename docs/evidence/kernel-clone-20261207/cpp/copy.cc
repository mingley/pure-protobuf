#include <charconv>
#include <cstdint>
#include <ctime>
#include <fstream>
#include <iostream>
#include <iterator>
#include <stdexcept>
#include <string>
#include <string_view>

#include "codec_cases.pb.h"
#include "google/protobuf/arena.h"
#include "google/protobuf/unknown_field_set.h"

namespace {
using google::protobuf::Arena;
using namespace std::string_literals;

void populate(cases::Empty&, bool) {}
void populate(cases::Scalars& message, bool) {
    message.set_id(7);
    message.set_seq(3);
    message.set_ok(true);
    message.set_status(cases::STATUS_OK);
    message.set_ts(1700000000);
    message.set_lat(1.5);
}
void populate(cases::Name& message, bool history) {
    for (char value = history ? 'a' : 'h'; value <= 'h'; ++value) {
        const std::string text(1024, value);
        message.set_name(text);
    }
}
void populate(cases::Node& root, bool) {
    auto* node = &root;
    for (int value = 1; value <= 4; ++value) {
        node->set_n(value);
        if (value < 4) node = node->mutable_child();
    }
}

bool typed_ok(const cases::Empty& message) {
    return message.GetReflection()->GetUnknownFields(message).empty();
}
bool typed_ok(const cases::Scalars& message) {
    return message.id() == 7 && message.seq() == 3 && message.ok()
        && message.status() == cases::STATUS_OK && message.ts() == 1700000000
        && message.lat() == 1.5;
}
bool typed_ok(const cases::Name& message) {
    return message.name() == std::string(1024, 'h');
}
bool typed_ok(const cases::Node& root) {
    auto* node = &root;
    for (int value = 1; value <= 4; ++value) {
        if (node->n() != value || node->has_child() != (value < 4)) return false;
        if (value < 4) node = &node->child();
    }
    return true;
}

void mutate(cases::Empty& message) {
    message.GetReflection()->MutableUnknownFields(&message)->AddVarint(99, 5);
}
void mutate(cases::Scalars& message) { message.set_ts(99); }
void mutate(cases::Name& message) { message.mutable_name()->at(511) = 'z'; }
void mutate(cases::Node& message) {
    message.mutable_child()->mutable_child()->mutable_child()->set_n(99);
}

std::string golden(std::string_view shape) {
    if (shape == "empty") return {};
    if (shape == "scalars") {
        return "\x08\x07\x10\x03\x18\x01\x20\x01\x28\x80\xe2\xcf\xaa\x06\x31"
               "\x00\x00\x00\x00\x00\x00\xf8\x3f"s;
    }
    if (shape == "name" || shape == "name8") return "\x0a\x80\x08"s + std::string(1024, 'h');
    if (shape == "node4") return "\x08\x01\x12\x0a\x08\x02\x12\x06\x08\x03\x12\x02\x08\x04"s;
    throw std::runtime_error("unknown shape: " + std::string(shape));
}

template <typename Message>
void check_message(const Message& message, const Arena& arena, const std::string& expected) {
    if (message.GetArena() != &arena) throw std::runtime_error("incorrect arena");
    if (!typed_ok(message)) throw std::runtime_error("typed field mismatch");
    std::string encoded;
    if (!message.SerializeToString(&encoded) || encoded != expected) {
        throw std::runtime_error("wire mismatch");
    }
}

template <typename Message>
void verify(bool history, const std::string& expected) {
    Arena destination_arena;
    auto* destination = Arena::Create<Message>(&destination_arena);
    {
        Arena source_arena;
        auto* source = Arena::Create<Message>(&source_arena);
        populate(*source, history);
        check_message(*source, source_arena, expected);
        destination->CopyFrom(*source);
        check_message(*destination, destination_arena, expected);
        mutate(*source);
        std::string encoded;
        if (typed_ok(*source) || !source->SerializeToString(&encoded) || encoded == expected) {
            throw std::runtime_error("mutation failed to change source");
        }
        check_message(*destination, destination_arena, expected);
    }
    check_message(*destination, destination_arena, expected);
}

uint64_t clock_ns(clockid_t id) {
    timespec value{};
    if (clock_gettime(id, &value) != 0) throw std::runtime_error("clock_gettime failed");
    return static_cast<uint64_t>(value.tv_sec) * 1000000000ULL + value.tv_nsec;
}

template <typename Message>
[[gnu::noinline]] void copies(const Message& source, uint64_t iterations) {
    for (uint64_t i = 0; i < iterations; ++i) {
        Arena destination_arena;
        auto* destination = Arena::Create<Message>(&destination_arena);
        destination->CopyFrom(source);
        asm volatile("" : : "r"(destination) : "memory");
    }
}

template <typename Message>
void run(std::string_view shape, const std::string& expected, uint64_t iterations) {
    const bool history = shape == "name8";
    verify<Message>(history, expected);
    if (iterations == 0) return;
    Arena source_arena;
    auto* source = Arena::Create<Message>(&source_arena);
    populate(*source, history);
    check_message(*source, source_arena, expected);

    copies(*source, iterations / 8);
    const auto wall_start = clock_ns(CLOCK_MONOTONIC);
    const auto cpu_start = clock_ns(CLOCK_PROCESS_CPUTIME_ID);
    copies(*source, iterations);
    const auto cpu_ns = clock_ns(CLOCK_PROCESS_CPUTIME_ID) - cpu_start;
    const auto wall_ns = clock_ns(CLOCK_MONOTONIC) - wall_start;
    std::cout << shape << ',' << iterations << ',' << wall_ns << ',' << cpu_ns << '\n';
}

void dispatch(std::string_view shape, const std::string& expected, uint64_t iterations) {
    if (shape == "empty") return run<cases::Empty>(shape, expected, iterations);
    if (shape == "scalars") return run<cases::Scalars>(shape, expected, iterations);
    if (shape == "name" || shape == "name8") return run<cases::Name>(shape, expected, iterations);
    if (shape == "node4") return run<cases::Node>(shape, expected, iterations);
    throw std::runtime_error("unknown shape: " + std::string(shape));
}
}  // namespace

int main(int argc, char** argv) {
    try {
        if (argc == 2 && std::string_view(argv[1]) == "--verify") {
            for (auto shape : {"empty", "scalars", "name", "name8", "node4"}) {
                dispatch(shape, golden(shape), 0);
            }
            std::cout << "verified empty,scalars,name,name8,node4\n";
            return 0;
        }
        if (argc == 4 && std::string_view(argv[1]) == "--verify") {
            std::ifstream input(argv[3], std::ios::binary);
            if (!input.is_open()) throw std::runtime_error("could not open wire fixture");
            std::string expected{std::istreambuf_iterator<char>(input), {}};
            if (input.bad()) throw std::runtime_error("could not read wire fixture");
            dispatch(argv[2], expected, 0);
            std::cout << "verified " << argv[2] << '\n';
            return 0;
        }
        if (argc == 3) {
            uint64_t n = 0;
            const std::string_view value = argv[2];
            const auto end = value.data() + value.size();
            const auto parsed = std::from_chars(value.data(), end, n);
            if (parsed.ec != std::errc{} || parsed.ptr != end || n == 0) {
                throw std::runtime_error("positive decimal iteration count required");
            }
            dispatch(argv[1], golden(argv[1]), n);
            return 0;
        }
        std::cerr << "usage: copy-cpp SHAPE ITERATIONS | --verify [SHAPE EXPECTED_WIRE_FILE]\n";
        return 2;
    } catch (const std::exception& e) {
        std::cerr << "copy-cpp: " << e.what() << '\n';
        return 1;
    }
}
