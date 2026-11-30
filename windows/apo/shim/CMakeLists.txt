# Build DLL APO Mic Studio. BELUM DIUJI DI WINDOWS.
# Prasyarat: `cargo build -p micstudio-apo --release` (menghasilkan
# target/release/micstudio_apo.lib), Visual Studio 2022, Windows SDK.
cmake_minimum_required(VERSION 3.20)
project(MicStudioApo CXX)

set(CMAKE_CXX_STANDARD 17)
set(RUST_PROFILE "release" CACHE STRING "Profil cargo (release/debug)")
set(RUST_LIB "${CMAKE_SOURCE_DIR}/../../../target/${RUST_PROFILE}/micstudio_apo.lib")

add_library(MicStudioApo SHARED MicStudioApo.cpp dllmain.cpp MicStudioApo.def)
target_compile_definitions(MicStudioApo PRIVATE UNICODE _UNICODE)
target_compile_options(MicStudioApo PRIVATE /W4 /permissive- /guard:cf /Qspectre /sdl)
target_link_options(MicStudioApo PRIVATE /guard:cf /DYNAMICBASE /NXCOMPAT /CETCOMPAT)
# Pustaka basis APO dari Windows SDK (nama dipastikan dari daftar pustaka SDK
# 10.0.26100 di runner CI: um\x64\audiobaseprocessingobject.lib dan
# audiomediatypecrt.lib). Ditautkan lewat nama; linker MSVC mencari di LIB SDK.
# synchronization: WaitOnAddress/WakeByAddress* yang dipakai std Rust.
target_link_libraries(MicStudioApo PRIVATE "${RUST_LIB}" audiobaseprocessingobject audiomediatypecrt
                      ole32 shell32 uuid ws2_32 userenv ntdll bcrypt advapi32 synchronization)
