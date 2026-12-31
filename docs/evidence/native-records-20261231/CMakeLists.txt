cmake_minimum_required(VERSION 3.15)
project(codec_peer C)
# Reuse the FASTTABLE library of the kernel comparison and add a build of the
# same sources without the fast parser.
get_filename_component(root "${CMAKE_CURRENT_SOURCE_DIR}/../../.." ABSOLUTE)
set(protobuf_SOURCE_DIR "${root}/third_party/protobuf")
add_subdirectory("${root}/bench/kernel" kernel)
include("${protobuf_SOURCE_DIR}/src/file_lists.cmake")
set(bootstrap "${protobuf_SOURCE_DIR}/upb/reflection/cmake")
set(utf8 "${protobuf_SOURCE_DIR}/third_party/utf8_range")
add_library(plain STATIC ${libupb_srcs}
    "${bootstrap}/google/protobuf/descriptor.upb_minitable.c" "${utf8}/utf8_range.c")
target_include_directories(plain PUBLIC "${protobuf_SOURCE_DIR}" "${bootstrap}" "${utf8}")
foreach(kind fast plain)
    add_executable(codec-${kind} "${root}/tests/proof/codec_benchmark/peer.c")
    target_link_libraries(codec-${kind} PRIVATE ${kind} m)
endforeach()
