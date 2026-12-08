use baude_wire::{
    Kind, Message, decode_line, encode_line,
    types::{Claude, Error, Hello, HelloReply, Input, Open, PeekReply, QueueChanged, Sessions},
};
use serde_json::{Value, json};

const SESSION_FIXTURE: &str = include_str!("fixtures/sessions.json");
const TRANSCRIPT_FIXTURE: &str = include_str!("fixtures/tools.jsonl");

fn roundtrip<T: Message>(json: &Value) -> T {
    let line = format!("{json}\n");
    let message = decode_line::<T>(line.as_bytes()).unwrap();
    let encoded = encode_line(&message).unwrap();
    assert_eq!(encoded.last(), Some(&b'\n'));
    assert_eq!(&serde_json::from_slice::<Value>(&encoded).unwrap(), json);
    message
}

#[test]
fn same_operation_in_different_directions() {
    assert_eq!(Hello::OP, HelloReply::OP);
    assert_eq!(Hello::KIND, Kind::Request);
    assert_eq!(HelloReply::KIND, Kind::Reply);
    let request = roundtrip::<Hello>(&json!({"op":"hello","as":"é","req":null}));
    let reply = roundtrip::<HelloReply>(&json!({"op":"hello"}));
    assert_eq!(request.req, Some(None));
    assert_eq!(reply.req, None);
    assert!(decode_line::<Hello>(br#"{"op":"ping"}"#).is_err());
    assert!(decode_line::<Hello>(br#"{"op":"hello","here":null}"#).is_err());
    // (a field this version doesn't know is ignored: a host or app a version ahead adds fields)
    assert!(decode_line::<Hello>(br#"{"op":"hello","unknown":1}"#).is_ok());
    roundtrip::<PeekReply>(&json!({"op":"peek","session":"s","browser":null,"terminal":null}));
    assert!(decode_line::<PeekReply>(br#"{"op":"peek","session":"s","browser":null}"#).is_err());
}

#[test]
fn existing_parity_fixtures_round_trip_as_wire_events() {
    let mut fixture: Value = serde_json::from_str(SESSION_FIXTURE).unwrap();
    let sessions = fixture["sessions"].as_array_mut().unwrap();
    for session in sessions.iter_mut() {
        let session = session.as_object_mut().unwrap();
        let folder = session.remove("folder").unwrap();
        session.insert("cwd".into(), folder);
        session.remove("ago");
    }
    roundtrip::<Sessions>(&json!({"op":"sessions","sessions":sessions}));

    for line in TRANSCRIPT_FIXTURE.lines() {
        let record: Value = serde_json::from_str(line).unwrap();
        roundtrip::<Claude>(&json!({"op":"claude","session":sessions[0]["id"],"msg":record}));
    }
}

#[test]
fn open_extensions_and_nested_union_round_trip() {
    roundtrip::<Input>(&json!({
        "op":"input",
        "session":"s",
        "msg":{"type":"user","message":{"content":[{"type":"text","text":"Olá"}]}},
        "trace":{"id":"a","span":"b","parent":null,"future":{"sampled":true}},
    }));
    roundtrip::<QueueChanged>(&json!({
        "op":"queue_changed",
        "session":"s",
        "queue":{"rev":1,"turns":[{"id":"q","text":"a","content":[{"type":"text","text":"a"}]}]},
    }));
    roundtrip::<Error>(
        &json!({"op":"error","code":"invalid_data_type","error":"invalid data type","req":3}),
    );
    roundtrip::<Open>(&json!({"op":"open","to":"h","t":17,"from":"another"}));
}

#[test]
fn integers_wider_than_i64_round_trip_in_required_and_nullable_fields() {
    let line = br#"{"op":"hello","version":184467440737095516160,"req":-184467440737095516160}"#;
    let value = serde_json::from_slice(line).unwrap();
    let msg = roundtrip::<Hello>(&value);
    assert_eq!(
        msg.version.unwrap().as_number().as_str(),
        "184467440737095516160"
    );
    assert_eq!(
        msg.req.unwrap().unwrap().as_number().as_str(),
        "-184467440737095516160"
    );
    assert!(decode_line::<Hello>(br#"{"op":"hello","version":1.0}"#).is_err());
    assert!(decode_line::<Hello>(br#"{"op":"hello","req":1e30}"#).is_err());
}

#[tokio::test]
async fn line_reader_skips_empty_lines_and_closes_at_the_first_invalid_frame() {
    use baude_wire::LineReader;
    use tokio::io::BufReader;

    let input = " \r\n\n{\"op\":\"ping\"}\n[]\n{\"op\":\"hello\"}\n";
    let mut reader = LineReader::new(BufReader::new(input.as_bytes()));
    assert_eq!(reader.read().await.unwrap(), Some(json!({"op":"ping"})));
    assert_eq!(reader.read().await.unwrap(), None);
    assert_eq!(reader.read().await.unwrap(), None);

    let input = br#"{"op":"ping"}"#;
    let mut reader = LineReader::new(BufReader::new(input.as_slice()));
    assert_eq!(reader.read().await.unwrap(), Some(json!({"op":"ping"})));
    assert_eq!(reader.read().await.unwrap(), None);
}

#[test]
fn a_request_is_decoded_once_by_its_op() {
    use baude_wire::{NotARequest, Request};
    let start = json!({"op": "start", "req": 4, "cwd": "/tmp", "prompt": "hi", "a_field_from_later": 1});
    let Ok(Request::Start(decoded)) = Request::decode(&start) else {
        panic!("start isn't a Start");
    };
    assert_eq!(decoded.cwd.as_deref(), Some("/tmp"));
    assert_eq!(Request::Start(decoded).op(), "start");
    assert!(matches!(
        Request::decode(&json!({"op": "no_such_op"})),
        Err(NotARequest::UnknownOp(op)) if op == "no_such_op"
    ));
    assert!(matches!(Request::decode(&json!({"req": 1})), Err(NotARequest::UnknownOp(op)) if op.is_empty()));
    assert!(matches!(
        Request::decode(&json!({"op": "start", "cwd": 3})),
        Err(NotARequest::Invalid { op, .. }) if op == "start"
    ));
}

#[test]
fn every_wire_type_is_built_from_its_default() {
    let error = baude_wire::types::Error { error: "no".into(), ..Default::default() };
    assert_eq!(serde_json::to_value(&error).unwrap(), json!({"op": "error", "error": "no"}));
}
