// libvosk is loaded at runtime via `libloading` so OWW-default builds do not
// require the shared library at link time. Android ships `libvosk.so` in jniLibs
// next to `libjarvis_ffi.so` when the Vosk backend is enabled.
fn main() {
    println!("cargo:rerun-if-env-changed=VOSK_LIB_DIR");
}
