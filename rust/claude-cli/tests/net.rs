//! The net under the tests: a program that is no stand-in is not started.

use std::path::PathBuf;

use marvin_claude::{Options, Prompt, Query};

#[tokio::test]
#[should_panic(expected = "would start the real Claude")]
async fn a_program_outside_the_temp_and_build_folders_is_not_started() {
    // Any file of the checkout stands for an installed program.
    let options = Options {
        executable: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"),
        ..Options::default()
    };
    let _ = Query::start(options, Prompt::Stream);
}
