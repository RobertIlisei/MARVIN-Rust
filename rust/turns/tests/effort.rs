//! The effort a turn runs with, by model.

use marvin_turns::effort::{clamp, resolve};

#[test]
fn a_model_runs_at_every_level_its_family_has() {
    for model in [
        "claude-fable-5-2",
        "claude-opus-5-6",
        "claude-sonnet-5-6",
        "claude-haiku-5-5",
    ] {
        for level in ["low", "medium", "high", "xhigh", "max"] {
            assert_eq!(resolve(Some(level), model), level, "{model}");
        }
    }
    assert_eq!(resolve(None, "claude-sonnet-5-6"), "high");
}

#[test]
fn a_level_the_family_lacks_falls_to_the_next_below() {
    assert_eq!(resolve(Some("xhigh"), "claude-opus-4-6"), "high");
    assert_eq!(resolve(Some("max"), "claude-opus-4-6"), "max");
    for model in ["claude-haiku-4-5-20251001", "vendor/other-model"] {
        assert_eq!(resolve(Some("max"), model), "high", "{model}");
        assert_eq!(resolve(Some("medium"), model), "medium", "{model}");
    }
}

#[test]
fn a_ceiling_holds() {
    let sonnet = "claude-sonnet-5-6";
    assert_eq!(clamp(Some("max"), Some("xhigh"), sonnet), "xhigh");
    assert_eq!(clamp(Some("low"), Some("xhigh"), sonnet), "low");
}
