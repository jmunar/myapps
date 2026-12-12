fn main() {
    println!(
        "cargo::rustc-env=BUILD_TIMESTAMP={}",
        jiff::Timestamp::now().strftime("%Y-%m-%d %H:%M UTC")
    );
}
