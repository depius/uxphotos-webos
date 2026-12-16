//! Production slot protocol, independent of the LS2 transport.
use serde_json::{json, Value};
use std::io;
use zeroize::Zeroizing;

const SLOT: &str = "record";
const LOGIN_KIND: &str = "com.github.depius.uxphotos.native.login:1";
const TRUST_KIND: &str = "com.github.depius.uxphotos.native.trust:1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Event {
    KindReady,
    RecordPresent,
    RecordAbsent,
    ReadbackInvalid,
    WriteConfirmed,
    DeletionConfirmed,
    WriteUnconfirmed,
    DeletionUnconfirmed,
}

impl Event {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::KindReady => "kind-ready",
            Self::RecordPresent => "record-present",
            Self::RecordAbsent => "record-absent",
            Self::ReadbackInvalid => "readback-invalid",
            Self::WriteConfirmed => "write-confirmed",
            Self::DeletionConfirmed => "deletion-confirmed",
            Self::WriteUnconfirmed => "write-unconfirmed",
            Self::DeletionUnconfirmed => "deletion-unconfirmed",
        }
    }
}

pub(super) fn slot_label(kind: &str) -> &'static str {
    match kind {
        LOGIN_KIND => "login",
        TRUST_KIND => "trust",
        _ => "unknown",
    }
}
pub(super) const MAX_VALUE: usize = 64 * 1024;

pub(crate) fn reference(reply: &Value) -> Result<(&Value, u64), String> {
    let rows = reply["results"]
        .as_array()
        .filter(|rows| rows.len() == 1)
        .ok_or("Unexpected DB8 put reply")?;
    let id = &rows[0]["id"];
    if !valid_id(id) {
        return Err("Invalid DB8-generated id".into());
    }
    let rev = rows[0]["rev"]
        .as_u64()
        .filter(|rev| *rev > 0)
        .ok_or("Invalid DB8 revision")?;
    Ok((id, rev))
}

pub(crate) fn valid_id(id: &Value) -> bool {
    id.as_u64().is_some_and(|id| id > 0)
        || id.as_str().is_some_and(|id| {
            !id.is_empty()
                && id.len() <= 128
                && id
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || b"+/_=-".contains(&ch))
        })
}

pub struct Snapshot {
    pub revision: Option<u64>,
    pub value: Option<Zeroizing<String>>,
}

struct Row {
    id: Value,
    revision: u64,
    value: Zeroizing<String>,
}

pub(super) fn kind(slot: &str) -> io::Result<&'static str> {
    match slot {
        "login" => Ok(LOGIN_KIND),
        "trust" => Ok(TRUST_KIND),
        _ => Err(io::ErrorKind::InvalidInput.into()),
    }
}

pub(super) fn rejection(code: Option<i64>) -> io::ErrorKind {
    match code {
        Some(-3963 | -3981) => io::ErrorKind::PermissionDenied,
        // Discard the connection/schema cache on a vanished kind; do not replay writes.
        Some(-3970) => io::ErrorKind::NotConnected,
        _ => io::ErrorKind::Other,
    }
}

fn find(db: &impl Database, kind: &str) -> io::Result<Option<Row>> {
    let mut reply = db.request(
        "find",
        json!({"query":{
            "from":kind, "where":[{"prop":"slot","op":"=","val":SLOT}], "limit":2
        }}),
    )?;
    let invalid = || {
        db.event(kind, Event::ReadbackInvalid);
        io::Error::from(io::ErrorKind::InvalidData)
    };
    if !reply["next"].is_null() {
        return Err(invalid());
    }
    let rows = reply["results"].as_array_mut().ok_or_else(invalid)?;
    if rows.len() > 1 {
        return Err(invalid());
    }
    let Some(row) = rows.first_mut() else {
        return Ok(None);
    };
    if row["_kind"] != kind || row["slot"] != SLOT || !valid_id(&row["_id"]) {
        return Err(invalid());
    }
    let revision = row["_rev"]
        .as_u64()
        .filter(|rev| *rev > 0)
        .ok_or_else(invalid)?;
    let Value::String(value) = std::mem::take(&mut row["value"]) else {
        return Err(invalid());
    };
    let value = Zeroizing::new(value);
    if value.len() > MAX_VALUE {
        return Err(invalid());
    }
    Ok(Some(Row {
        id: row["_id"].take(),
        revision,
        value,
    }))
}

/// The owner creates its schema before the first query, just as on the
/// qualified B7 native route. A denial is never treated as an empty slot.
pub(super) trait Database {
    fn request(&self, method: &'static str, payload: Value) -> io::Result<Value>;
    fn event(&self, kind: &str, event: Event);
}

pub(super) struct Slots<D> {
    pub(super) db: D,
    ready: Vec<&'static str>,
}

impl<D: Database> Slots<D> {
    pub(super) fn new(db: D) -> Self {
        Self {
            db,
            ready: Vec::with_capacity(2),
        }
    }

    fn ensure(&mut self, kind: &'static str) -> io::Result<()> {
        if !self.ready.contains(&kind) {
            self.db.request(
                "putKind",
                json!({
                    "id":kind, "owner":crate::runtime::APP_ID, "private":true, "sync":false,
                    "indexes":[{"name":"slot", "props":[{"name":"slot"}]}]
                }),
            )?;
            self.ready.push(kind);
            self.db.event(kind, Event::KindReady);
        }
        Ok(())
    }

    pub(super) fn read(&mut self, kind: &'static str) -> io::Result<Snapshot> {
        self.ensure(kind)?;
        let row = find(&self.db, kind)?;
        self.db.event(
            kind,
            if row.is_some() {
                Event::RecordPresent
            } else {
                Event::RecordAbsent
            },
        );
        Ok(match row {
            Some(row) => Snapshot {
                revision: Some(row.revision),
                value: Some(row.value),
            },
            None => Snapshot {
                revision: None,
                value: None,
            },
        })
    }

    /// A user explicitly revoked their remembered login, including any write whose
    /// acknowledgement was lost. Never use this operation for background renewal.
    #[cfg(any(test, feature = "engineering"))]
    pub(super) fn forget_login(&mut self) -> io::Result<()> {
        self.forget_login_if(|_| Ok(true)).map(|_| ())
    }

    pub(super) fn forget_login_if(
        &mut self,
        matches_account: impl FnOnce(&str) -> io::Result<bool>,
    ) -> io::Result<bool> {
        let login = kind("login")?;
        self.ensure(login)?;
        let current = find(&self.db, login)?;
        if let Some(row) = &current {
            if !matches_account(&row.value)? {
                return Ok(false);
            }
        }
        self.remove_current(login, current)?;
        Ok(true)
    }

    fn remove_current(&self, kind: &str, before: Option<Row>) -> io::Result<()> {
        let result = self.remove_and_verify(kind, before);
        self.db.event(
            kind,
            if result.is_ok() {
                Event::DeletionConfirmed
            } else {
                Event::DeletionUnconfirmed
            },
        );
        result
    }

    fn remove_and_verify(&self, kind: &str, before: Option<Row>) -> io::Result<()> {
        if let Some(row) = before {
            let deleted = self
                .db
                .request("del", json!({"ids":[row.id],"purge":true}))?;
            if !deleted["results"]
                .as_array()
                .is_some_and(|rows| rows.len() == 1 && rows[0]["id"] == row.id)
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if find(&self.db, kind)?.is_some() {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        Ok(())
    }

    pub(super) fn replace(
        &mut self,
        kind: &'static str,
        expected: Option<u64>,
        value: Option<&str>,
    ) -> io::Result<Option<u64>> {
        self.ensure(kind)?;
        let before = find(&self.db, kind)?;
        if before.as_ref().map(|row| row.revision) != expected {
            return Err(io::ErrorKind::Interrupted.into());
        }

        let Some(value) = value else {
            self.remove_current(kind, before)?;
            return Ok(None);
        };
        let result = self.put_and_verify(kind, before, value);
        self.db.event(
            kind,
            if result.is_ok() {
                Event::WriteConfirmed
            } else {
                Event::WriteUnconfirmed
            },
        );
        result.map(Some)
    }

    fn put_and_verify(&self, kind: &str, before: Option<Row>, value: &str) -> io::Result<u64> {
        let mut object = json!({"_kind":kind,"slot":SLOT,"value":value});
        if let Some(row) = before.as_ref() {
            object["_id"] = row.id.clone();
            object["_rev"] = json!(row.revision);
        }
        let reply = self.db.request("put", json!({"objects":[object]}))?;
        let (id, revision) = reference(&reply).map_err(|_| io::ErrorKind::InvalidData)?;
        let after = find(&self.db, kind)?;
        if before
            .as_ref()
            .is_some_and(|row| row.id != *id || revision <= row.revision)
            || !after
                .is_some_and(|row| row.id == *id && row.revision == revision && *row.value == value)
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(revision)
    }
}
