fn main() {
    // Python symbols are resolved when the module is loaded (macOS needs this
    // for a plain `cargo build`; maturin passes it itself).
    pyo3_build_config::add_extension_module_link_args();
}
