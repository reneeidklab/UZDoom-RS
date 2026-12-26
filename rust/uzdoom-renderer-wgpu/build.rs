use std::env;
use std::path::PathBuf;

// Gera o cabeçalho C/C++ da API FFI do renderer wgpu.
// Saída: rust/include/uzdoom_renderer_wgpu.h (mesma pasta do uzdoom_rs_core.h).
fn main() {
    println!("cargo:rerun-if-changed=src/ffi.rs");
    println!("cargo:rerun-if-changed=build.rs");

    let crate_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let output = crate_dir.join("..").join("include").join("uzdoom_renderer_wgpu.h");

    let bindings = cbindgen::Builder::new()
        .with_crate(&crate_dir)
        .with_language(cbindgen::Language::C)
        .with_cpp_compat(true)
        .with_include_guard("UZDOOM_RENDERER_WGPU_H")
        .with_documentation(true)
        .generate()
        .expect("cbindgen: falha ao gerar bindings");

    bindings.write_to_file(&output);
}
