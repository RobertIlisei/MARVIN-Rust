//! What the program writes does not grow the host without end, and a program
//! that talks much is still answered.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use std::time::Duration;

use marvin_claude::{Message, MessageKind, Options, Prompt, Query};

mod common;
use common::TempDir;

const INIT: &str = r#"read -r init
echo '{"type":"control_response","response":{"subtype":"success","request_id":"marvin_1","response":{}}}'
"#;
const RESULT: &str = "echo '{\"type\":\"result\",\"subtype\":\"success\"}'\ncat >/dev/null\n";

/// A line of one kilobyte, many times over.
fn flood(times: usize) -> String {
    let pad = "x".repeat(1000);
    format!("yes '{{\"type\":\"stream_event\",\"pad\":\"{pad}\"}}' | head -n {times}\n")
}

fn program(dir: &TempDir, script: &str) -> Options {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.path().join("claude");
    std::fs::write(&path, format!("#!/bin/sh\n{INIT}{script}")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    Options {
        executable: path,
        cwd: Some(dir.path().to_path_buf()),
        max_queued_bytes: Some(32 * 1024),
        ..Options::default()
    }
}

async fn drain(query: &mut Query) -> Vec<Result<Message, marvin_claude::Error>> {
    let handle = query.handle();
    let mut all = Vec::new();
    tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(message) = query.next().await {
            if message
                .as_ref()
                .is_ok_and(|m| m.kind() == MessageKind::Result)
            {
                handle.end_input().await;
            }
            all.push(message);
        }
    })
    .await
    .expect("the run never ended");
    all
}

#[tokio::test]
async fn a_line_over_the_limit_ends_the_run_with_an_error() {
    let dir = TempDir::new("long-line");
    let script = "head -c 200000 /dev/zero | tr '\\0' 'y'\necho\ncat >/dev/null\n";
    let mut options = program(&dir, script);
    options.max_line_bytes = Some(64 * 1024);
    let mut query = Query::start(options, Prompt::Stream).unwrap();
    let all = drain(&mut query).await;
    let last = all.last().expect("an end");
    assert!(
        matches!(last, Err(e) if e.to_string().contains("longer than")),
        "{last:?}"
    );
}

#[tokio::test]
async fn a_program_nobody_reads_is_made_to_wait() {
    let dir = TempDir::new("pressure");
    let script = format!("{}touch written\n{RESULT}", flood(4000));
    let mut query = Query::start(program(&dir, &script), Prompt::Stream).unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        !dir.path().join("written").exists(),
        "4 MB were taken while nothing was read"
    );
    let all = drain(&mut query).await;
    assert_eq!(all.len(), 4001);
    assert!(all.iter().all(Result::is_ok));
}

/// The caller asks something while it is not reading: the answer lies behind
/// all that output.
#[tokio::test]
async fn an_answer_behind_much_output_still_arrives() {
    let dir = TempDir::new("chatty");
    let script = format!(
        "{}while read -r line; do case \"$line\" in *marvin_2*) break;; esac; done\n\
         echo '{{\"type\":\"control_response\",\"response\":{{\"subtype\":\"success\",\"request_id\":\"marvin_2\",\"response\":{{\"totalTokens\":7}}}}}}'\n{RESULT}",
        flood(3000)
    );
    let mut options = program(&dir, &script);
    // Far less than is written, and four times it is more.
    options.max_queued_bytes = Some(1024 * 1024);
    let mut query = Query::start(options, Prompt::Stream).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let handle = query.handle();
    let usage = tokio::time::timeout(Duration::from_secs(15), handle.context_usage("summary"))
        .await
        .expect("the answer was held back by output nobody read")
        .unwrap();
    assert_eq!(usage["totalTokens"], 7);
    assert_eq!(drain(&mut query).await.len(), 3001);
}

/// Asking for something lets the output through, not without end.
#[tokio::test]
async fn output_far_past_the_limit_ends_the_run() {
    let dir = TempDir::new("endless");
    let script = format!("{}cat >/dev/null\n", flood(3000));
    let mut query = Query::start(program(&dir, &script), Prompt::Stream).unwrap();
    let handle = query.handle();
    let asked = tokio::time::timeout(Duration::from_secs(15), handle.context_usage("summary"))
        .await
        .expect("the run has to end");
    assert!(asked.is_err());
    let all = drain(&mut query).await;
    let last = all.last().expect("an end");
    assert!(
        matches!(last, Err(e) if e.to_string().contains("more than")),
        "{last:?}"
    );
}
