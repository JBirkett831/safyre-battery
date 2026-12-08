use std::path::Path;

use safyre_battery::battery;

fn main() {
    let reading =
        battery::find(Path::new("/sys/class/power_supply")).and_then(|b| battery::read(&b, None));
    println!("{reading:?}");
}
