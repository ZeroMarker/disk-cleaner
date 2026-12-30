mod cache;
mod clean;
mod cli;
mod display;
mod safety;
mod scan;
mod tools;
mod util;

use anyhow::Result;

fn main() -> Result<()> {
    cli::run()
}
