# Basis Universal in Unone

`basis_universal/` holds Basis Universal 2.50 (Apache-2.0, see `basis_universal/LICENSE`),
taken unmodified from the `vendored/` directory of the crates.io package `basisu_c_sys` 0.9.1.
That crate is not used directly because its build needs bindgen and libclang.

`build.rs` compiles the encoder, `transcoder/basisu_transcoder.cpp` and `zstd/zstd.c` with the
PVRTC, ATC and FXT1 transcoders and OpenCL turned off. `src/lib.rs` declares the C functions of
`encoder/basisu_wasm_api.h` and `transcoder/basisu_wasm_transcoder_api.h` by hand and wraps them
for `game asset ktx2` (docs/ktx2-textures.md). The native player builds without the `encoder`
feature: the transcoder, its C functions and `zstd/zstddeclib.c` only. The transcoder does not
compile with `BASISD_SUPPORT_UASTC_HDR=0` or `BASISD_SUPPORT_XUASTC=0`. It also writes the `KTXorientation` key, which the
encoder leaves out.

The Web player transcodes with the separate build in `web/vendor/basis/` (three.js r179); the
tests check that it reads the files this encoder writes.

To update: replace `basis_universal/` with a newer release, keep the defines in `build.rs` and the
signatures in `src/lib.rs` in step with the two headers, then run `cargo test -p unone-basisu`, the native player's tests
and `node --test web/shared/ktx2-images.test.mjs`.
