//! One room's access list. The caller authenticates the local owner separately
//! and commits each change atomically before returning a new bearer secret.

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const INVITE_SECONDS: i64 = 24 * 60 * 60;
const SESSION_SECONDS: i64 = 30 * 24 * 60 * 60;
const OWNER_ID: &str = "owner";

#[derive(Copy, Clone, Eq, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Role {
    Owner,
    Manager,
    Collaborator,
    Viewer,
}

impl Role {
    pub(super) fn can_write(self) -> bool {
        self != Self::Viewer
    }

    pub(super) fn can_manage(self) -> bool {
        matches!(self, Self::Owner | Self::Manager)
    }

    // Applies both to the target's current role and the requested new one.
    fn controls(self, target: Self) -> bool {
        match target {
            Self::Owner => false,
            Self::Manager => self == Self::Owner,
            Self::Collaborator | Self::Viewer => self.can_manage(),
        }
    }
}

#[derive(Clone, Serialize)]
pub(super) struct Actor {
    pub id: String,
    pub name: String,
    pub role: Role,
}

impl Actor {
    pub(super) fn owner() -> Self {
        Self {
            id: OWNER_ID.into(),
            name: "Owner".into(),
            role: Role::Owner,
        }
    }
}

// Public ids and bearer secrets are always generated independently. rand's
// default generator is cryptographically secure and seeded by the OS.
pub(super) fn random_id() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

fn digest(secret: &str) -> [u8; 32] {
    Sha256::digest(secret.as_bytes()).into()
}

#[derive(Serialize, Deserialize)]
struct Entry {
    id: String,
    name: String,
    role: Role,
    pending: bool,
    expires: i64,
    digest: [u8; 32],
}

impl Entry {
    fn live(&self, now: i64) -> bool {
        self.expires > now && self.role != Role::Owner && self.id != OWNER_ID
    }
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Membership {
    entries: Vec<Entry>,
}

impl Membership {
    pub(super) fn actor(&self, token: &str) -> Result<Actor> {
        let now = Utc::now().timestamp();
        let hash = digest(token);
        let entry = self
            .entries
            .iter()
            .find(|e| !e.pending && e.live(now) && e.digest == hash)
            .context("Invalid or expired room session")?;
        Ok(Actor {
            id: entry.id.clone(),
            name: entry.name.clone(),
            role: entry.role,
        })
    }

    pub(super) fn join(&mut self, invite: &str) -> Result<String> {
        let now = Utc::now().timestamp();
        let hash = digest(invite);
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.pending && e.live(now) && e.digest == hash)
            .context("Invalid or expired room invite")?;
        let token = random_id();
        entry.digest = digest(&token);
        entry.pending = false;
        entry.expires = now + SESSION_SECONDS;
        Ok(token)
    }

    // A cached manager Actor must not outlive a demotion, expiry or revocation.
    fn can_manage(&self, who: &Actor, now: i64) -> bool {
        match who.role {
            Role::Owner => who.id == OWNER_ID,
            Role::Manager => self
                .entries
                .iter()
                .any(|e| e.id == who.id && e.live(now) && !e.pending && e.role == Role::Manager),
            _ => false,
        }
    }

    pub(super) fn manage(&mut self, who: &Actor, body: &Value) -> Result<Value> {
        let now = Utc::now().timestamp();
        ensure!(
            self.can_manage(who, now),
            "Only room managers can manage access"
        );
        let requested_role = || -> Result<Role> {
            let role: Role = serde_json::from_value(body["role"].clone())
                .map_err(|_| anyhow::anyhow!("Unknown room role"))?;
            ensure!(who.role.controls(role), "Cannot assign this role");
            Ok(role)
        };
        match body["op"].as_str() {
            Some("invite") => {
                let role = requested_role()?;
                let name = body["name"].as_str().unwrap_or_default().trim();
                ensure!(
                    !name.is_empty()
                        && name.chars().count() <= 80
                        && !name.contains(char::is_control),
                    "Enter a name of up to 80 characters"
                );
                let invite = random_id();
                self.entries.retain(|e| e.live(now));
                ensure!(
                    self.entries.len() < 100,
                    "Remove an invite or member first."
                );
                ensure!(
                    !["owner", "you", "hive"].contains(&name.to_lowercase().as_str())
                        && !self
                            .entries
                            .iter()
                            .any(|e| e.name.to_lowercase() == name.to_lowercase()),
                    "Choose a different, unique name for this person."
                );
                self.entries.push(Entry {
                    id: random_id(),
                    name: name.into(),
                    role,
                    pending: true,
                    expires: now + INVITE_SECONDS,
                    digest: digest(&invite),
                });
                Ok(json!({ "invite": invite }))
            }
            Some(op @ ("role" | "revoke")) => {
                let id = body["id"].as_str().context("Missing member id")?;
                let index = self
                    .entries
                    .iter()
                    .position(|e| e.id == id && e.live(now))
                    .context("Unknown room member or invite")?;
                ensure!(
                    who.id != id && who.role.controls(self.entries[index].role),
                    "Cannot manage this member or invite"
                );
                if op == "role" {
                    self.entries[index].role = requested_role()?;
                } else {
                    self.entries.remove(index);
                }
                Ok(json!({}))
            }
            _ => bail!("Unknown room membership operation"),
        }
    }

    pub(super) fn people(&self, who: &Actor) -> Value {
        let now = Utc::now().timestamp();
        let show_pending = self.can_manage(who, now);
        let mut people =
            vec![json!({"id": OWNER_ID, "name": "Owner", "role": Role::Owner, "pending": false})];
        for e in &self.entries {
            if e.live(now) && (!e.pending || show_pending) {
                let expires = DateTime::from_timestamp(e.expires, 0)
                    .map(|time| time.to_rfc3339_opts(SecondsFormat::Secs, true));
                people.push(json!({"id": e.id, "name": e.name, "role": e.role,
                    "pending": e.pending, "expires": expires}));
            }
        }
        Value::Array(people)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invite(room: &mut Membership, who: &Actor, role: Role) -> Result<String> {
        let name = format!("Pat {}", room.entries.len());
        let reply = room.manage(who, &json!({"op":"invite", "name":name, "role":role}))?;
        Ok(reply["invite"].as_str().unwrap().into())
    }

    #[test]
    fn invitation_becomes_one_independent_room_session() -> Result<()> {
        let owner = Actor::owner();
        let mut room = Membership::default();
        let link = invite(&mut room, &owner, Role::Viewer)?;
        assert_eq!(URL_SAFE_NO_PAD.decode(&link)?.len(), 32);
        let stored = serde_json::to_string(&room)?;
        assert!(!stored.contains(&link));
        assert!(room.actor(&link).is_err());
        let mut other = Membership::default();
        assert!(other.join(&link).is_err());
        let mut room: Membership = serde_json::from_str(&stored)?;
        let token = room.join(&link)?;
        assert_ne!(link, token);
        let stored = serde_json::to_string(&room)?;
        assert!(!stored.contains(&token));
        let mut room: Membership = serde_json::from_str(&stored)?;
        assert!(room.join(&link).is_err());
        assert!(room.join(&token).is_err());
        assert!(room.actor(&link).is_err());
        assert!(other.actor(&token).is_err());
        let viewer = room.actor(&token)?;
        assert!(!viewer.role.can_write());
        assert!(room.actor(&viewer.id).is_err());
        assert!(invite(&mut room, &viewer, Role::Collaborator).is_err());
        let second = invite(&mut room, &owner, Role::Collaborator)?;
        let public = room.people(&viewer);
        assert_eq!(public.as_array().unwrap().len(), 2);
        assert_eq!(public[0]["role"], "owner");
        assert_eq!(public[1]["id"], viewer.id);
        assert_eq!(public[1]["pending"], false);
        let private = room.people(&owner);
        assert_eq!(private[2]["pending"], true);
        assert!(!private.to_string().contains(&second));
        let second_token = room.join(&second)?;
        room.manage(&owner, &json!({"op":"revoke", "id":viewer.id}))?;
        assert!(room.actor(&token).is_err());
        assert!(room.actor(&second_token)?.role.can_write());
        Ok(())
    }

    #[test]
    fn only_owner_controls_managers_and_nobody_can_grant_owner() -> Result<()> {
        let mut room = Membership::default();
        let owner = Actor::owner();
        assert!(invite(&mut room, &owner, Role::Owner).is_err());
        let link = invite(&mut room, &owner, Role::Manager)?;
        let token = room.join(&link)?;
        let manager = room.actor(&token)?;
        assert!(invite(&mut room, &manager, Role::Manager).is_err());
        let peer = invite(&mut room, &owner, Role::Manager)?;
        let pending = room.people(&manager)[2]["id"].clone();
        assert!(
            room.manage(&manager, &json!({"op":"revoke", "id":pending}))
                .is_err()
        );
        let peer_token = room.join(&peer)?;
        let peer = room.actor(&peer_token)?;
        for id in [&owner.id, &manager.id, &peer.id] {
            assert!(
                room.manage(&manager, &json!({"op":"revoke", "id":id}))
                    .is_err()
            );
            assert!(
                room.manage(&manager, &json!({"op":"role", "id":id, "role":"viewer"}))
                    .is_err()
            );
        }
        let link = invite(&mut room, &manager, Role::Viewer)?;
        let guest = room.join(&link)?;
        let id = room.actor(&guest)?.id;
        let promote = json!({"op":"role", "id":id, "role":"manager"});
        assert!(room.manage(&manager, &promote).is_err());
        assert!(room.manage(&room.actor(&guest)?, &promote).is_err());
        room.manage(
            &manager,
            &json!({"op":"role", "id":id, "role":"collaborator"}),
        )?;
        let role = room.actor(&guest)?.role;
        assert!(role.can_write() && !role.can_manage());
        room.manage(&owner, &promote)?;
        assert!(room.actor(&guest)?.role.can_manage());
        room.manage(
            &owner,
            &json!({"op":"role", "id":manager.id, "role":"viewer"}),
        )?;
        assert!(!room.actor(&token)?.role.can_write());
        assert!(invite(&mut room, &manager, Role::Viewer).is_err());
        Ok(())
    }

    #[test]
    fn revoked_and_expired_entries_cannot_join_or_authenticate() -> Result<()> {
        let owner = Actor::owner();
        let mut room = Membership::default();
        let link = invite(&mut room, &owner, Role::Viewer)?;
        let id = room.people(&owner)[1]["id"].clone();
        room.manage(&owner, &json!({"op":"revoke", "id":id}))?;
        assert!(room.join(&link).is_err());
        let link = invite(&mut room, &owner, Role::Manager)?;
        room.entries[0].expires = Utc::now().timestamp();
        assert!(room.join(&link).is_err());
        let link = invite(&mut room, &owner, Role::Manager)?;
        let token = room.join(&link)?;
        room.entries[0].expires = Utc::now().timestamp();
        assert!(room.actor(&token).is_err());
        assert_eq!(room.people(&owner).as_array().unwrap().len(), 1);
        Ok(())
    }
}
