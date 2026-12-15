# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.

cmake_minimum_required(VERSION 3.24)
project(golden LANGUAGES C)
set(FP_LIB_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../target/debug" CACHE PATH "Rust cdylib directory")
add_executable(check-golden check.c)
target_compile_features(check-golden PRIVATE c_std_11)
target_include_directories(check-golden PRIVATE ../../include)
if(MSVC)
  target_compile_definitions(check-golden PRIVATE _CRT_SECURE_NO_WARNINGS)
  target_link_options(check-golden PRIVATE /STACK:16777216)
  target_link_libraries(check-golden PRIVATE "${FP_LIB_DIR}/fineprint_ffi.dll.lib")
  add_custom_command(TARGET check-golden POST_BUILD COMMAND ${CMAKE_COMMAND} -E copy_if_different
    "${FP_LIB_DIR}/fineprint_ffi.dll" "$<TARGET_FILE_DIR:check-golden>")
else()
  target_link_libraries(check-golden PRIVATE "${FP_LIB_DIR}/libfineprint_ffi${CMAKE_SHARED_LIBRARY_SUFFIX}")
endif()
