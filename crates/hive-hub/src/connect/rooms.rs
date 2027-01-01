//! One transaction per operation, including invite consumption and budget
//! reservation. File contents are separate blobs, never owner paths.
use super::{
    agent,
    membership::{Actor, Membership, random_id},
};
use crate::server::Handler;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::Utc;
use hive_store::Store;
use rusqlite::{Connection, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

pub(super) const EXPIRED: &str =
    "This room link or sign-in is no longer valid. Ask for a new invite.";
#[derive(Debug)]
pub(super) struct Notice(&'static str);
impl std::fmt::Display for Notice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Notice {}

#[derive(Serialize, Deserialize, Default)]
struct Room {
    id: String,
    name: String,
    mode: String,
    source: String,
    messages: Vec<Value>,
    files: Vec<Value>,
    tasks: Vec<Value>,
    memory: Vec<Value>,
    budget: u64,
}

fn database(store: &Store) -> Result<Connection> {
    ensure!(!store.home.is_empty());
    let path = Path::new(&store.home).join("connect.sqlite");
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS rooms(id TEXT PRIMARY KEY,room TEXT NOT NULL,members TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS files(room TEXT NOT NULL,id TEXT NOT NULL, bytes BLOB NOT NULL,PRIMARY KEY(room,id));")?;
    Ok(db)
}
fn read(db: &Connection, id: &str) -> Result<(Room, Membership)> {
    let (room, members): (String, String) = db
        .query_row("SELECT room,members FROM rooms WHERE id=?1", [id], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .context(EXPIRED)?;
    Ok((
        serde_json::from_str(&room)?,
        serde_json::from_str(&members)?,
    ))
}
fn save(db: &Connection, room: &Room, members: &Membership) -> Result<()> {
    let data = serde_json::to_string(room)?;
    ensure!(
        data.len() <= 4 * 1024 * 1024,
        Notice("Room is full. Start a new room.")
    );
    db.execute(
        "INSERT OR REPLACE INTO rooms VALUES(?1,?2,?3)",
        params![room.id, data, serde_json::to_string(members)?],
    )?;
    Ok(())
}
fn text<'a>(b: &'a Value, k: &str, limit: usize) -> Result<&'a str> {
    let value = b[k].as_str().unwrap_or("").trim();
    ensure!(
        !value.is_empty() && value.chars().count() <= limit,
        Notice("Enter a shorter, non-empty value.")
    );
    Ok(value)
}
fn find<'a>(list: &'a mut [Value], id: &str) -> Result<&'a mut Value> {
    list.iter_mut()
        .find(|v| v["id"] == id)
        .context("Item not found")
}
fn message(name: &str, kind: &str, text: &str) -> Value {
    json!({"id":random_id(),"name":name,"kind":kind,"text":text,"at":Utc::now().to_rfc3339()})
}
fn context(room: &Room) -> String {
    // Only explicit room text. No project/session identifiers, credentials,
    // owner memory, paths, member data, file contents or tools.
    let mut lines = Vec::new();
    let mut remaining = 24000;
    for record in room
        .memory
        .iter()
        .rev()
        .take(30)
        .chain(room.tasks.iter().rev().take(30))
        .chain(room.messages.iter().rev())
    {
        if matches!(
            record["kind"].as_str(),
            Some("pending" | "error" | "waiting")
        ) {
            continue;
        }
        let words = record["text"].as_str().unwrap_or("");
        let label = match record["done"].as_bool() {
            Some(true) => "Done",
            Some(false) => "Task",
            None => record["name"].as_str().unwrap_or("Memory"),
        };
        let mut line = format!("{label}: {words}");
        if let Some(name) = record["assignee"].as_str().filter(|s| !s.is_empty()) {
            line.push_str(&format!(" (assigned to {name})"));
        }
        if remaining == 0 {
            break;
        }
        line.truncate(line.floor_char_boundary(remaining));
        remaining -= line.len();
        lines.push(line);
    }
    lines.reverse();
    format!("{}\n{}", room.name, lines.join("\n"))
}
fn projects(store: &Store) -> Result<Vec<Value>> {
    let mut list = Vec::new();
    for p in store.work_projects()? {
        list.push(json!({"mode":"work","source":p.project.id,"name":p.project.name}));
    }
    for p in store.projects(true)? {
        list.push(json!({"mode":"code","source":p.slug,"name":if p.name.is_empty(){&p.slug}else{&p.name}}));
    }
    Ok(list)
}
fn history(store: &Store, room: &Room, b: &Value) -> Result<Value> {
    let sessions = match room.mode.as_str() {
        "work" => store.work_project_sessions(&room.source, 500)?,
        "code" => store
            .chat_list(false, 5000)?
            .into_iter()
            .filter(|c| c.mode != "work" && c.project == room.source)
            .collect(),
        _ => Vec::new(),
    };
    if let Some(session) = b["session"].as_str() {
        ensure!(sessions.iter().any(|c| c.id == session));
        let messages = store
            .chat_messages(session, 0)?
            .into_iter()
            .filter(|m| matches!(m.role.as_str(), "user" | "assistant"))
            .map(|m| json!({"role":m.role,"text":m.content}))
            .collect::<Vec<_>>();
        Ok(json!({"messages":messages}))
    } else {
        Ok(
            json!({"sessions":sessions.into_iter().map(|c|json!({"id":c.id,"title":c.title})).collect::<Vec<_>>()}),
        )
    }
}

pub(super) fn request(
    handler: &Handler,
    b: &Value,
    owner: bool,
    origin: &str,
    token: &str,
) -> Result<Value> {
    let store = handler.store.as_ref().context("Hive isn’t ready.")?;
    let op = text(b, "op", 24)?;
    let mut db = database(store)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if owner && op == "list" {
        let rooms=tx.prepare("SELECT id,json_extract(room,'$.name'),json_extract(room,'$.mode'),json_extract(room,'$.source') FROM rooms ORDER BY rowid DESC")?.query_map([],|row|Ok(json!({"id":row.get::<_,String>(0)?,"name":row.get::<_,String>(1)?,"mode":row.get::<_,String>(2)?,"source":row.get::<_,String>(3)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
        return Ok(json!({"rooms":rooms,"projects":projects(store)?,"origin":origin}));
    }
    if owner && op == "create" {
        let mode = text(b, "mode", 12)?;
        let source = if mode == "home" {
            ""
        } else {
            let source = text(b, "source", 160)?;
            ensure!(
                projects(store)?
                    .iter()
                    .any(|p| p["mode"] == mode && p["source"] == source),
                "Choose an active project."
            );
            source
        };
        let room = Room {
            id: random_id(),
            name: text(b, "name", 160)?.into(),
            mode: mode.into(),
            source: source.into(),
            ..Default::default()
        };
        save(&tx, &room, &Membership::default())?;
        tx.commit()?;
        return Ok(json!({"id":room.id}));
    }
    let id = text(b, "room", 64)?;
    let (mut room, mut members) = read(&tx, id)?;
    if !owner && op == "join" {
        let token = members.join(text(b, "invite", 64)?).context(EXPIRED)?;
        save(&tx, &room, &members)?;
        tx.commit()?;
        return Ok(json!({"token":token}));
    }
    let actor = if owner {
        Actor::owner()
    } else {
        members.actor(token).context(EXPIRED)?
    };
    let target = b["id"].as_str().unwrap_or("");
    let mut reply = json!({});
    let mut job = None;
    match op {
        "read" => {
            let mut view = serde_json::to_value(&room)?;
            view["me"] = json!(actor);
            view["people"] = members.people(&actor);
            view["origin"] = json!(origin);
            if !owner {
                view["source"] = json!("");
            }
            return Ok(view);
        }
        "history" if owner => return history(store, &room, b),
        "download" => {
            let bytes: Vec<u8> = tx.query_row(
                "SELECT bytes FROM files WHERE room=?1 AND id=?2",
                [id, target],
                |row| row.get(0),
            )?;
            return Ok(json!({"data":STANDARD.encode(bytes)}));
        }
        "leave" if !owner => {
            members.manage(&Actor::owner(), &json!({"op":"revoke","id":actor.id}))?;
        }
        // Only the owner, and only on request: no manager, timer or limit
        // deletes a room. Its links then answer EXPIRED, like any unknown id.
        "delete" if owner => {
            tx.execute("DELETE FROM files WHERE room=?1", [id])?;
            tx.execute("DELETE FROM rooms WHERE id=?1", [id])?;
            tx.commit()?;
            return Ok(reply);
        }
        _ if !actor.role.can_write() => bail!(Notice("This room is read-only.")),
        "invite" | "role" | "revoke" => {
            if op == "invite" {
                ensure!(!origin.is_empty(), "Connect first.");
            }
            let result = members.manage(&actor, b)?;
            if let Some(invite) = result["invite"].as_str() {
                reply = json!({"link":format!("{origin}/connect/?room={id}#invite={invite}")});
            }
        }
        "message" | "import" | "ask" => {
            ensure!(op != "import" || owner);
            let words = text(b, "text", if op == "import" { 64000 } else { 4000 })?;
            let kind = match op {
                "ask" => "waiting",
                "import" => "history",
                _ => "message",
            };
            let msg = message(&actor.name, kind, words);
            let question = msg["id"].as_str().unwrap().to_owned();
            room.messages.push(msg);
            if op == "ask" && room.budget > 0 {
                room.budget -= 1;
                job = Some(question);
            }
        }
        "budget" if owner => {
            room.budget = b["budget"]
                .as_u64()
                .filter(|n| *n <= 100)
                .context("Choose 0–100 replies.")?
        }
        "approve" | "decline" if owner => {
            let record = find(&mut room.messages, target)?;
            ensure!(
                record["kind"] == "waiting",
                "This question was already handled."
            );
            if op == "approve" {
                job = Some(target.into());
            } else {
                record["kind"] = json!("message");
                room.messages
                    .push(message("Owner", "message", "Agent request declined."));
            }
        }
        "upload" => {
            let name = text(b, "name", 240)?;
            ensure!(!name.contains(['/', '\\']) && !name.chars().any(char::is_control));
            let data = STANDARD.decode(b["data"].as_str().context("Missing file")?)?;
            let used: u64 = room.files.iter().filter_map(|f| f["size"].as_u64()).sum();
            ensure!(
                data.len() <= 5 * 1024 * 1024
                    && used + data.len() as u64 <= 100 * 1024 * 1024
                    && room.files.len() < 500,
                Notice("Limit: 5 MB per file and 100 MB or 500 files per room.")
            );
            let key = random_id();
            tx.execute("INSERT INTO files VALUES(?1,?2,?3)", params![id, key, data])?;
            room.files
                .push(json!({"id":key,"name":name,"by":actor.name,"size":data.len()}));
        }
        "remove_file" if actor.role.can_manage() => {
            tx.execute("DELETE FROM files WHERE room=?1 AND id=?2", [id, target])?;
            room.files.retain(|v| v["id"] != target);
        }
        "memory" | "task" => {
            let mut item = json!({"id":random_id(),"text":text(b,"text",2000)?,"by":actor.name});
            if op == "task" {
                let assignee = b["assignee"].as_str().unwrap_or("");
                ensure!(
                    assignee.is_empty()
                        || members
                            .people(&actor)
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|p| p["name"] == assignee && p["pending"] == false)
                );
                item["assignee"] = json!(assignee);
                item["done"] = json!(false);
                room.tasks.push(item);
            } else {
                room.memory.push(item);
            }
        }
        // Only the local owner may turn a room suggestion into work for
        // the Code team. Send the reviewed brief, never the chat or files.
        "handoff" if owner && room.mode == "code" => {
            let item = find(&mut room.tasks, target)?;
            ensure!(item["board"].is_null(), "Already sent to the project.");
            ensure!(
                store
                    .project(&room.source)?
                    .is_some_and(|p| p.status == "active"),
                "This project is not active."
            );
            let brief = text(b, "brief", 2000)?;
            let title: String = brief
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(120)
                .collect();
            let task = hive_tasks::new(store, &room.source, &title, brief, 0, "human")?;
            item["board"] = json!(task.id);
        }
        "toggle" => {
            let task = find(&mut room.tasks, target)?;
            task["done"] = json!(task["done"] != true);
        }
        "remove_memory" if actor.role.can_manage() => room.memory.retain(|v| v["id"] != target),
        _ => bail!("That action isn’t available."),
    }
    if let Some(question) = job {
        ensure!(
            !room.messages.iter().any(|m| m["kind"] == "pending"
                && m["at"]
                    .as_str()
                    .and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok())
                    .is_some_and(|ts| Utc::now().timestamp() - ts.timestamp() < 90)),
            Notice("Hive is answering another question. Try again shortly.")
        );
        let record = find(&mut room.messages, &question)?;
        record["kind"] = json!("question");
        let words = record["text"].as_str().unwrap().to_owned();
        let prompt = context(&room);
        let pending = message("Hive", "pending", "Thinking…");
        let key = pending["id"].as_str().unwrap().to_owned();
        room.messages.push(pending);
        save(&tx, &room, &members)?;
        tx.commit()?;
        // No transaction held while the provider works. Publish only to the
        // originating room, even if other participants have written meanwhile.
        let result = agent::answer(handler, &prompt, &words);
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (mut latest, acl) = read(&tx, id)?;
        *find(&mut latest.messages, &key)? = match result {
            Ok(answer) => message("Hive", "agent", &answer),
            Err(_) => message(
                "Hive",
                "error",
                "Hive couldn’t reply. Ask the owner to check the chat provider.",
            ),
        };
        save(&tx, &latest, &acl)?;
        tx.commit()?;
    } else {
        save(&tx, &room, &members)?;
        tx.commit()?;
    }
    Ok(reply)
}
