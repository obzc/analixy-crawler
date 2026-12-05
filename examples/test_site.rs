//! Local test site for manual testing: `cargo run --example test_site`
#[path = "../tests/common/mod.rs"]
mod common;

fn main() {
    let site = common::start(8765, std::time::Duration::from_millis(200));
    println!(
        "Test site: {}/   (sitemap: {}/sitemap.xml)",
        site.base, site.base
    );
    loop {
        std::thread::park();
    }
}
