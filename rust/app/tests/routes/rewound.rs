//! What the next message resumes after a conversation was taken back, in the
//! engine that ran it: no restart in between.

use serde_json::{Value, json};

use super::{Door, World, scripted, transcript, turns_of, world};

const FIRST: &str = "11111111-1111-4111-8111-111111111111";

/// The conversation the program was told to go on with, per start.
fn resumed(world: &World, script: &str) -> Option<String> {
    let log = world.project.parent().unwrap().join("log");
    let log = std::fs::read_to_string(log.join(format!("{script}-1.jsonl")))
        .unwrap_or_else(|e| panic!("{script}: {e}: {:#?}", transcript(world, "s")));
    let start: Value = serde_json::from_str(log.lines().next().unwrap()).unwrap();
    let argv: Vec<String> = serde_json::from_value(start["argv"].clone()).unwrap();
    argv.iter()
        .find_map(|a| a.strip_prefix("--resume=").map(str::to_string))
}

async fn rewind(door: &Door, world: &World, mut body: Value) -> Value {
    body["projectId"] = "p".into();
    body["marvinSessionId"] = "s".into();
    let answer = door
        .client
        .post(door.at("/api/sessions/rewind"))
        .header("x-marvin-client", "1")
        .header("x-marvin-supervisor-token", door.token(world))
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    let (status, text) = (answer.status(), answer.text().await.unwrap());
    assert_eq!(status, 200, "{text}");
    serde_json::from_str(&text).unwrap()
}

/// Takes the last message back; answers the conversation the engine wrote down
/// for the next one.
async fn take_back(door: &Door, world: &World, turn: usize) -> Value {
    let turn = turns_of(world, "s", "turn.started")[turn]["turnId"].clone();
    let body = json!({"action": "apply", "scope": "conversation", "turnId": turn});
    rewind(door, world, body).await;
    turns_of(world, "s", "turn.rewound").pop().unwrap()["sdkSessionId"].clone()
}

#[tokio::test]
async fn the_next_message_does_not_know_what_was_taken_back() {
    let world = world();
    let one = |name: &str, says: &str| {
        json!({"name": name, "match": says, "session": FIRST,
               "steps": [{"say": format!("Heard {says}.")}, {"result": {}}]})
    };
    let door = scripted(
        &world,
        // The newest first: the note about a rewind quotes what was taken back.
        json!({"scripts": [
            one("e", "message echo"), one("d", "message delta"), one("c", "message charlie"),
            one("b", "message bravo"), one("a", "message alpha")]}),
    )
    .await;
    super::said(&door, &world, "message alpha").await;
    super::said(&door, &world, "message bravo").await;
    assert_eq!(resumed(&world, "a"), None);
    assert_eq!(resumed(&world, "b").as_deref(), Some(FIRST));

    let shortened = take_back(&door, &world, 1).await;
    let shortened = shortened.as_str().expect("a shortened copy");
    assert_ne!(shortened, FIRST);
    super::said(&door, &world, "message charlie").await;
    assert_eq!(resumed(&world, "c").as_deref(), Some(shortened));

    // Undone, the conversation is the one from before.
    let again = take_back(&door, &world, 2).await;
    assert_ne!(again.as_str(), Some(shortened));
    rewind(&door, &world, json!({"action": "undo"})).await;
    super::said(&door, &world, "message delta").await;
    assert_eq!(resumed(&world, "d").as_deref(), Some(shortened));

    // Nothing is left before the first message: a conversation of its own.
    assert_eq!(take_back(&door, &world, 0).await, Value::Null);
    super::said(&door, &world, "message echo").await;
    assert_eq!(
        resumed(&world, "e"),
        None,
        "{:?}",
        transcript(&world, "s").last()
    );
}
