fn main() {
    // (the target triple a feed's packages are picked by: a release's names have it)
    println!("cargo:rustc-env=BAUDE_TARGET={}", std::env::var("TARGET").unwrap());
}
