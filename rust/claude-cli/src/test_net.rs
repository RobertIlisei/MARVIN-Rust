//! The net under the tests: in a test run only a stand-in is started, because
//! the real program would use the user's login.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

static LIVE: AtomicBool = AtomicBool::new(false);

/// Set on a program a test starts itself (the engine), which cannot tell.
const MARK: &str = "MARVIN_TEST_STANDINS_ONLY";

/// For an `#[ignore]`d live test, which is meant to reach the real program.
pub fn allow_real_program_for_live_test() {
    LIVE.store(true, Ordering::SeqCst);
}

/// Call before starting `executable` as Claude.
///
/// # Panics
/// In a test run, for anything but a stand-in: an error could be swallowed.
pub fn refuse_real_program_under_test(executable: &Path) {
    let Ok(this) = std::env::current_exe() else {
        return;
    };
    let tests = profile_of_a_test_binary(&this);
    if LIVE.load(Ordering::SeqCst) || (tests.is_none() && std::env::var_os(MARK).is_none()) {
        return;
    }
    let built = tests.or_else(|| this.parent()).unwrap_or(&this);
    assert!(
        is_stand_in(executable, built),
        "{} would start the real Claude at {}: use a stand-in in the temp folder or a built fake",
        std::thread::current().name().unwrap_or("a test"),
        executable.display()
    );
}

/// The profile folder (`target/debug`) when `this` is a test binary. Cargo puts
/// those in `deps/`, or in `build/<package>/<hash>/out/`; nothing else runs there.
fn profile_of_a_test_binary(this: &Path) -> Option<&Path> {
    let dir = this.parent()?;
    let named = |p: &Path, name: &str| p.file_name().is_some_and(|n| n == name);
    if named(dir, "deps") {
        return dir.parent();
    }
    let build = dir.ancestors().nth(3)?;
    (named(dir, "out") && named(build, "build")).then(|| build.parent())?
}

fn is_stand_in(executable: &Path, built: &Path) -> bool {
    // A path that is not there starts nothing.
    let Ok(real) = executable.canonicalize() else {
        return true;
    };
    let within = |dir: PathBuf| dir.canonicalize().is_ok_and(|d| real.starts_with(d));
    let system = (real.starts_with("/bin") || real.starts_with("/usr/bin"))
        && real.file_name().is_some_and(|n| n != "claude");
    system || within(std::env::temp_dir()) || within(built.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_cargo_layouts_are_a_test_and_a_built_program_is_not() {
        let profile = Some(Path::new("/t/debug"));
        for test in ["/t/debug/deps/a-1", "/t/debug/build/pkg/1f/out/a-1"] {
            assert_eq!(profile_of_a_test_binary(Path::new(test)), profile, "{test}");
        }
        for built in [
            "/t/debug/marvin-app",
            "/Applications/A.app/Contents/MacOS/a",
        ] {
            assert_eq!(profile_of_a_test_binary(Path::new(built)), None, "{built}");
        }
    }
}
