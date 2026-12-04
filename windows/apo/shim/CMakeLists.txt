# Build DLL APO Mic Studio. BELUM DIUJI DI WINDOWS.
# Prasyarat: `cargo build -p micstudio-apo --release` (menghasilkan
# target/release/micstudio_apo.lib), Visual Studio 2022, Windows SDK.
cmake_minimum_required(VERSION 3.20)
project(MicStudioApo CXX)

set(CMAKE_CXX_STANDARD 17)
set(RUST_PROFILE "release" CACHE STRING "Profil cargo (release/debug)")
set(RUST_LIB "${CMAKE_SOURCE_DIR}/../../../target/${RUST_PROFILE}/micstudio_apo.lib")

add_library(MicStudioApo SHARED MicStudioApo.cpp dllmain.cpp MicStudioApo.def)
# CRT statis (/MT), sama dengan pustaka Rust (.cargo/config.toml,
# +crt-static). Rust selalu memakai CRT rilis (libcmt), juga di profil debug,
# jadi varian Debug (/MTd) tidak dipakai. DLL tidak butuh vcruntime140.dll.
set_property(TARGET MicStudioApo PROPERTY MSVC_RUNTIME_LIBRARY "MultiThreaded")
target_compile_definitions(MicStudioApo PRIVATE UNICODE _UNICODE)
# CLSID mengikuti profil pustaka Rust (bukan konfigurasi C++), agar sama
# dengan aplikasi yang dibangun dengan profil cargo yang sama.
# Nama DLL juga dibedakan (windows/app/src/paths.rs), sehingga aplikasi debug
# tidak pernah mendaftarkan CLSID debug untuk DLL rilis, atau sebaliknya.
if(RUST_PROFILE STREQUAL "debug")
  target_compile_definitions(MicStudioApo PRIVATE MICSTUDIO_DEBUG_CLSID)
  set_target_properties(MicStudioApo PROPERTIES OUTPUT_NAME "MicStudioApo-debug")
elseif(NOT RUST_PROFILE STREQUAL "release")
  message(FATAL_ERROR "RUST_PROFILE harus release atau debug")
endif()
target_compile_options(MicStudioApo PRIVATE /W4 /permissive- /guard:cf /Qspectre /sdl)
target_link_options(MicStudioApo PRIVATE /guard:cf /DYNAMICBASE /NXCOMPAT /CETCOMPAT)
# Pustaka basis APO dari Windows SDK (nama dipastikan dari daftar pustaka SDK
# 10.0.26100 di runner CI: um\x64\audiobaseprocessingobject.lib dan
# audiomediatypecrt.lib). Ditautkan lewat nama; linker MSVC mencari di LIB SDK.
# synchronization: WaitOnAddress/WakeByAddress* yang dipakai std Rust.
target_link_libraries(MicStudioApo PRIVATE "${RUST_LIB}" audiobaseprocessingobject audiomediatypecrt
                      ole32 shell32 uuid ws2_32 userenv ntdll bcrypt advapi32 synchronization)

# Harness Lapisan 1 (windows/apo/harness, DECISIONS D50): memuat DLL di atas
# lewat LoadLibrary, tanpa registrasi. Tidak ditautkan ke DLL.
option(MICSTUDIO_BUILD_HARNESS "Bangun MicStudioApoHarness.exe" ON)
if(MICSTUDIO_BUILD_HARNESS)
  add_executable(MicStudioApoHarness ${CMAKE_SOURCE_DIR}/../harness/apo_harness.cpp)
  set_property(TARGET MicStudioApoHarness PROPERTY MSVC_RUNTIME_LIBRARY "MultiThreaded")
  target_compile_definitions(MicStudioApoHarness PRIVATE UNICODE _UNICODE)
  target_compile_options(MicStudioApoHarness PRIVATE /W4 /permissive- /EHsc)
  target_link_libraries(MicStudioApoHarness PRIVATE audiomediatypecrt ole32 uuid shell32)
  add_dependencies(MicStudioApoHarness MicStudioApo)
endif()
