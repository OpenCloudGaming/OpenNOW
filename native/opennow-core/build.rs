fn main() {
    // The Windows build compiles the application icon and passes it in; see NativeRuntime.cmake.
    println!("cargo::rerun-if-env-changed=OPENNOW_LAUNCHER_RESOURCE");
    if let Some(resource) = std::env::var_os("OPENNOW_LAUNCHER_RESOURCE") {
        println!("cargo::rerun-if-changed={}", resource.display());
        println!(
            "cargo::rustc-link-arg-bin=opennow-launcher={}",
            resource.display()
        );
    }
}
