fn main() {
    // Hidden: `--demo-tilt` pushes the water sideways for a second at start,
    // for screenshots of the slosh.
    let demo_tilt = std::env::args().skip(1).any(|a| a == "--demo-tilt");
    if let Err(e) = safyre_battery::app::run(demo_tilt) {
        eprintln!("safyre-battery: {e:#}");
        std::process::exit(1);
    }
}
