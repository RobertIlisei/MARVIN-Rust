//! One run over a data folder, for `difftest/bench.sh`: `practice_run data project`.

use marvin_base::paths::DataDir;
use marvin_practice_loop::Store;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let data = args.next().ok_or("data folder")?;
    let project = args.next().ok_or("project")?;
    let report = Store::new(DataDir(data.into())).run(&project, &Default::default())?;
    println!(
        "read {} sessions, {} occurrences",
        report.record["sessionsRead"], report.record["occurrences"]
    );
    Ok(())
}
