//! Compare complete snapshots from the pinned npm/cli Arborist checkout.
#[path = "../tests/support/ideal_tap_full.rs"]
mod ideal_tap_full;

use std::{env, path::Path};

fn main() {
    let input = env::args_os().nth(1).expect("missing ideal tree fixture");
    let mode = env::args().nth(2);
    ideal_tap_full::replay(Path::new(&input), mode.as_deref());
}
