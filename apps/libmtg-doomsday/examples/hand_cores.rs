//! Rewrite `src/goldfish/hand_cores.txt` from the planner:
//!
//!     cargo run --release --example hand_cores > src/goldfish/hand_cores.txt.new

fn main() {
    print!("{}", libmtg_doomsday::goldfish::hand_table::find_cores());
}
