use super::*;
use crate::test_helpers_http::{additions_project, additions_store, handler};
use hive_store::chat::Conversation;
use std::io::{Read, Write};

fn join(h: &Handler, id: &Value, role: &str, name: &str) -> Result<String> {
    let invite = rooms::request(
        h,
        &json!({"room":id,"op":"invite","role":role,"name":name}),
        true,
        "https://rooms.example.org",
        "",
    )?;
    let code = invite["link"]
        .as_str()
        .unwrap()
        .split_once("#invite=")
        .unwrap()
        .1;
    let body = json!({"room":id,"op":"join","invite":code});
    let token = rooms::request(h, &body, false, "", "")?;
    assert!(rooms::request(h, &body, false, "", "").is_err());
    Ok(token["token"].as_str().unwrap().to_owned())
}

#[test]
fn room_roles_files_and_revocation() -> Result<()> {
    let _guard = crate::test_helpers::serial();
    let store = additions_store(false);
    additions_project(&store, "demo");
    let h = handler(&store);
    let owner = |b: Value| rooms::request(&h, &b, true, "", "");
    let id = &owner(json!({"op":"create","mode":"home","name":"Household"}))?["id"];
    let other = &owner(json!({"op":"create","mode":"code","source":"demo","name":"Code"}))?["id"];
    let code_token = join(&h, other, "manager", "Ava")?;
    owner(json!({"op":"task","room":other,"text":"Add a graph"}))?;
    let task = owner(json!({"op":"read","room":other}))?["tasks"][0]["id"].clone();
    let handoff = json!({"op":"handoff","room":other,"id":task,"brief":"Plot the daily count"});
    assert!(rooms::request(&h, &handoff, false, "", &code_token).is_err());
    owner(handoff.clone())?;
    assert!(owner(handoff).is_err());
    let token = join(&h, id, "viewer", "Ava")?;
    let guest = |b: Value| rooms::request(&h, &b, false, "", &token);
    let view = guest(json!({"op":"read","room":id}))?;
    assert!(guest(json!({"op":"read","room":other})).is_err());
    assert!(guest(json!({"op":"message","room":id,"text":"Hello"})).is_err());
    let user = &view["me"]["id"];
    owner(json!({"op":"role","role":"collaborator","id":user,"room":id}))?;
    guest(json!({"op":"task","room":id,"text":"Send receipt","assignee":"Ava"}))?;
    guest(json!({"op":"upload","room":id,"name":"example.txt","data":"YWJj"}))?;
    let files = owner(json!({"op":"read","room":id}))?;
    let file = &files["files"][0]["id"];
    assert_eq!(
        guest(json!({"op":"download","room":id,"id":file}))?["data"],
        "YWJj"
    );
    assert!(owner(json!({"op":"download","room":other,"id":file})).is_err());
    assert!(guest(json!({"op":"remove_file","room":id,"id":file})).is_err());
    owner(json!({"op":"role","role":"manager","id":user,"room":id}))?;
    guest(json!({"op":"remove_file","room":id,"id":file}))?;
    assert!(guest(json!({"op":"budget","room":id,"budget":10})).is_err());
    owner(json!({"op":"revoke","room":id,"id":user}))?;
    assert!(guest(json!({"op":"read","room":id})).is_err());
    Ok(())
}

#[test]
fn only_the_owner_deletes_a_room_and_its_files() -> Result<()> {
    let _guard = crate::test_helpers::serial();
    let store = additions_store(false);
    let h = handler(&store);
    let owner = |b: Value| rooms::request(&h, &b, true, "", "");
    let db = rusqlite::Connection::open(std::path::Path::new(&store.home).join("connect.sqlite"))?;
    // The rooms and files rows one room has.
    let rows = |id: &Value| -> Result<(i64, i64)> {
        Ok(db.query_row(
            "SELECT (SELECT count(*) FROM rooms WHERE id=?1),(SELECT count(*) FROM files WHERE room=?1)",
            [id.as_str().unwrap()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    };
    let id = &owner(json!({"op":"create","mode":"home","name":"Household"}))?["id"];
    let kept = &owner(json!({"op":"create","mode":"home","name":"Club"}))?["id"];
    for room in [id, kept] {
        owner(json!({"op":"upload","room":room,"name":"a.txt","data":"YWJj"}))?;
        owner(json!({"op":"upload","room":room,"name":"b.txt","data":"YWJj"}))?;
    }

    // No guest may delete, whatever the role, and nothing changes.
    let delete = json!({"op":"delete","room":id});
    let read = json!({"op":"read","room":id});
    let mut tokens = vec![String::new()];
    for role in ["viewer", "collaborator", "manager"] {
        tokens.push(join(&h, id, role, role)?);
    }
    let before = owner(read.clone())?;
    for token in &tokens {
        assert!(rooms::request(&h, &delete, false, "", token).is_err());
    }
    assert_eq!(owner(read.clone())?, before);
    assert_eq!(rows(id)?, (1, 2));

    owner(delete.clone())?;
    assert_eq!(rows(id)?, (0, 0));
    assert_eq!(rows(kept)?, (1, 2));
    for token in &tokens {
        let refused = rooms::request(&h, &read, false, "", token).unwrap_err();
        assert_eq!(refused.to_string(), rooms::EXPIRED);
    }
    let list = owner(json!({"op":"list"}))?;
    assert_eq!(list["rooms"].as_array().unwrap().len(), 1);
    assert_eq!(&list["rooms"][0]["id"], kept);
    assert!(owner(delete).is_err());
    Ok(())
}

#[test]
fn provider_receives_only_the_approved_excerpt_and_shared_memory() -> Result<()> {
    let _guard = crate::test_helpers::serial();
    let store = additions_store(false);
    let wp = store.work_project_create("Board pack", "", "private background")?;
    store.chat_create(&Conversation {
        id: "session1".into(),
        mode: "work".into(),
        status: "idle".into(),
        work_project: wp.id.clone(),
        ..Default::default()
    })?;
    store.chat_add_message(
        "session1",
        "user",
        "Q3 approved; private draft",
        &Value::Null,
    )?;
    let h = handler(&store);
    store.set_setting("human", "ask.model", "fake-1")?;
    let fake = Arc::new(hive_provider_fake::new(hive_provider_fake::Script {
        replies: vec![hive_provider_fake::Reply {
            content: "Q3 approved".into(),
            ..Default::default()
        }],
        ..Default::default()
    }));
    let provider = store.setting("provider", hive_provider::DEFAULT);
    let key = format!(
        "{provider}\0{}",
        crate::harness::provider_settings_fingerprint(store.provider_settings())
    );
    h.provider_cache.lock().unwrap().insert(key, fake.clone());
    let owner = |b: Value| rooms::request(&h, &b, true, "", "");
    let id = &owner(json!({"op":"create","mode":"work","source":wp.id,"name":"Board pack"}))?["id"];
    let other = &owner(json!({"op":"create","mode":"home","name":"Other"}))?["id"];
    owner(json!({"op":"memory","room":other,"text":"unrelated receipt"}))?;
    let preview = owner(json!({"op":"history","room":id,"session":"session1"}))?;
    assert!(preview.to_string().contains("private draft"));
    owner(json!({"op":"import","room":id,"text":"Q3 approved"}))?;
    let token = join(&h, id, "collaborator", "Ava")?;
    let guest = |b: Value| rooms::request(&h, &b, false, "", &token);
    assert!(guest(json!({"op":"history","room":id,"session":"session1"})).is_err());
    guest(json!({"op":"memory","room":id,"text":"review Friday"}))?;
    guest(json!({"op":"ask","room":id,"text":"What changed?"}))?;
    let view = guest(json!({"op":"read","room":id}))?;
    let question = &view["messages"][1]["id"];
    assert_eq!(view["messages"][1]["kind"], "waiting");
    assert!(fake.requests().is_empty());
    assert!(guest(json!({"op":"approve","room":id,"id":question})).is_err());
    owner(json!({"op":"approve","room":id,"id":question}))?;
    let requests = fake.requests();
    assert_eq!(requests.len(), 1);
    let prompt = &requests[0].messages[1].content;
    assert!(prompt.contains("Q3 approved") && prompt.contains("review Friday"));
    assert!(!prompt.contains("private") && !prompt.contains("unrelated"));
    assert!(requests[0].tools.is_empty());
    let updated = guest(json!({"op":"read","room":id}))?;
    assert_eq!(updated["messages"][2]["text"], "Q3 approved");
    assert!(!updated.to_string().contains("private"));
    Ok(())
}

/// One request on the real guest listener: the status and the body.
fn send(port: u64, method: &str, path: &str, headers: &str, body: &str) -> Result<(u16, String)> {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", u16::try_from(port)?))?;
    stream.set_read_timeout(Some(std::time::Duration::from_secs(30)))?;
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply)?;
    let (head, body) = reply.split_once("\r\n\r\n").unwrap_or((&reply, ""));
    let status = head.split(' ').nth(1).unwrap_or("").parse()?;
    Ok((status, body.to_owned()))
}

// The guest port is all that other people reach: a request on it is a
// member's, never the owner's, whatever it asks for or claims.
#[test]
fn the_guest_listener_never_acts_as_the_owner() -> Result<()> {
    let _guard = crate::test_helpers::serial();
    let store = additions_store(false);
    let h = handler(&store);
    let owner = |b: Value| rooms::request(&h, &b, true, "", "");
    let id = &owner(json!({"op":"create","mode":"home","name":"Household"}))?["id"];
    let token = join(&h, id, "viewer", "Ada")?;
    let state = h
        .connect
        .state(&h, &json!({"op":"start","method":"local"}))?;
    let port = state["port"].as_u64().unwrap();
    let origin = format!("Origin: {}\r\n", state["origin"].as_str().unwrap());
    let marked = format!("{origin}X-Hive-Connect: 1\r\n");
    let member = format!("{marked}X-Room-Session: {token}\r\n");
    let api =
        |headers: &str, body: Value| send(port, "POST", "/connect/api", headers, &body.to_string());

    // The page and what a member may read.
    assert_eq!(send(port, "GET", "/connect/", "", "")?.0, 200);
    let (status, body) = api(&marked, json!({"op":"where"}))?;
    assert!(
        status == 200 && body.contains(r#"{"guest":true}"#),
        "{body}"
    );
    assert_eq!(api(&member, json!({"op":"read","room":id}))?.0, 200);

    // Nothing of the console is there.
    for path in ["/", "/api/v1/projects", "/connect/../api/v1/projects"] {
        assert_eq!(send(port, "GET", path, "", "")?.0, 404, "{path}");
    }

    // No owner operation, with or without a member's sign-in.
    for headers in [&marked, &member] {
        for body in [
            json!({"op":"list"}),
            json!({"op":"create","mode":"home","name":"Mine"}),
            json!({"op":"delete","room":id}),
            json!({"op":"budget","room":id,"budget":100}),
            json!({"op":"history","room":id}),
            json!({"op":"stop","room":id}),
        ] {
            let (status, reply) = api(headers, body.clone())?;
            assert!(matches!(status, 400 | 401), "{body}: {status} {reply}");
            assert!(reply.contains(r#"{"error":"#), "{body}: {reply}");
        }
    }
    assert_eq!(
        owner(json!({"op":"list"}))?["rooms"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(owner(json!({"op":"read","room":id}))?["budget"], 0);
    assert_ne!(h.connect.state(&h, &json!({"op":"state"}))?["origin"], "");

    // Another site's page, or a request without the page's marker.
    for headers in [
        "X-Hive-Connect: 1\r\n",
        "Origin: https://elsewhere.example\r\nX-Hive-Connect: 1\r\n",
        origin.as_str(),
    ] {
        assert_eq!(api(headers, json!({"op":"where"}))?.0, 403, "{headers}");
    }
    Ok(())
}
