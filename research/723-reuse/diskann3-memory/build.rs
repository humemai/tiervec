fn main() {
    // the pin of the kit this program was built for (run_ab.sh sets KIT_PIN): compiled in, so that a result line can name it
    println!("cargo:rerun-if-env-changed=KIT_PIN");
    println!(
        "cargo:rustc-env=KIT_PIN_BUILT={}",
        std::env::var("KIT_PIN").unwrap_or_else(|_| "dev".into())
    );
}
