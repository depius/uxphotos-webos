//! Exercise the production slot protocol with synthetic DB8 responses on any host.
#[path = "../src/native_db8/slots.rs"]
mod slots;

mod runtime {
    pub const APP_ID: &str = "com.github.depius.uxphotos";
}

use serde_json::{json, Value};
use slots::{kind, slot_label, Database, Event, Slots};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io,
};

#[derive(Default)]
struct Fake {
    records: RefCell<HashMap<String, Option<Value>>>,
    revision: Cell<u64>,
    deny_kind: Cell<bool>,
    write_error: Cell<Option<i64>>,
    corrupt_read: Cell<bool>,
    lose_next_readback: Cell<bool>,
    calls: RefCell<Vec<&'static str>>,
    events: RefCell<Vec<(String, Event)>>,
}

impl Database for &Fake {
    fn event(&self, kind: &str, event: Event) {
        self.events.borrow_mut().push((kind.to_owned(), event));
    }

    fn request(&self, method: &'static str, body: Value) -> io::Result<Value> {
        self.calls.borrow_mut().push(method);
        let mut records = self.records.borrow_mut();
        Ok(match method {
            "putKind" => {
                assert_eq!(body["owner"], runtime::APP_ID);
                assert_eq!(body["private"], true);
                assert_eq!(body["sync"], false);
                assert_eq!(
                    body["indexes"],
                    json!([{"name":"slot","props":[{"name":"slot"}]}])
                );
                if self.deny_kind.get() {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                records
                    .entry(body["id"].as_str().unwrap().to_owned())
                    .or_default();
                json!({"returnValue":true})
            }
            "find" => {
                let query = &body["query"];
                assert_eq!(
                    query["where"],
                    json!([{"prop":"slot","op":"=","val":"record"}])
                );
                let row = records
                    .get(query["from"].as_str().unwrap())
                    .ok_or(io::ErrorKind::PermissionDenied)?;
                if row.is_some() && self.lose_next_readback.replace(false) {
                    return Err(io::ErrorKind::NotConnected.into());
                }
                let mut rows: Vec<_> = row.iter().cloned().collect();
                if self.corrupt_read.get() && !rows.is_empty() {
                    rows[0]["_rev"] = json!(0);
                }
                json!({"returnValue":true,"results":rows})
            }
            "put" => {
                if let Some(code) = self.write_error.get() {
                    return Err(slots::rejection(Some(code)).into());
                }
                let mut row = body["objects"][0].clone();
                let key = row["_kind"].as_str().unwrap().to_owned();
                let entry = records
                    .get_mut(&key)
                    .ok_or(io::ErrorKind::PermissionDenied)?;
                if let Some(old) = entry.as_ref() {
                    assert_eq!(row["_rev"], old["_rev"]);
                    assert_eq!(row["_id"], old["_id"]);
                }
                let rev = self.revision.get() + 1;
                self.revision.set(rev);
                let id = entry
                    .as_ref()
                    .map(|r| r["_id"].clone())
                    .unwrap_or_else(|| json!(rev));
                row["_id"] = id.clone();
                row["_rev"] = json!(rev);
                *entry = Some(row);
                json!({"returnValue":true,"results":[{"id":id,"rev":rev}]})
            }
            "del" => {
                assert_eq!(body["purge"], true);
                let id = &body["ids"][0];
                let entry = records
                    .values_mut()
                    .find(|r| r.as_ref().is_some_and(|row| row["_id"] == *id))
                    .unwrap();
                *entry = None;
                json!({"returnValue":true,"results":[{"id":id}]})
            }
            _ => panic!("Unexpected DB8 method"),
        })
    }
}

#[test]
fn diagnostic_stages_distinguish_provisioning_absence_and_bad_readback() {
    let fake = Fake::default();
    let login = kind("login").unwrap();
    let mut slots = Slots::new(&fake);

    fake.deny_kind.set(true);
    assert_eq!(
        slots.read(login).map(|_| ()).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(*fake.calls.borrow(), ["putKind"]);
    assert!(fake.events.borrow().is_empty());

    fake.deny_kind.set(false);
    assert!(slots.read(login).unwrap().value.is_none());
    let rev = slots.replace(login, None, Some("synthetic-value")).unwrap();
    fake.corrupt_read.set(true);
    assert_eq!(
        slots.read(login).map(|_| ()).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    fake.corrupt_read.set(false);
    slots.replace(login, rev, None).unwrap();

    let events = fake.events.borrow();
    let labels: Vec<_> = events
        .iter()
        .map(|(kind, event)| (slot_label(kind), event.label()))
        .collect();
    assert_eq!(
        labels,
        [
            ("login", "kind-ready"),
            ("login", "record-absent"),
            ("login", "write-confirmed"),
            ("login", "readback-invalid"),
            ("login", "deletion-confirmed"),
        ],
    );
}

#[test]
fn fresh_install_relaunch_and_separate_slot_cleanup() {
    let fake = Fake::default();
    let login = kind("login").unwrap();
    let trust = kind("trust").unwrap();
    let mut slots = Slots::new(&fake);
    let empty = slots.read(login).unwrap();
    assert!(empty.value.is_none() && empty.revision.is_none());
    assert_eq!(*fake.calls.borrow(), ["putKind", "find"]);
    let login_rev = slots
        .replace(login, None, Some("synthetic-session"))
        .unwrap();
    let trust_rev = slots.replace(trust, None, Some("synthetic-trust")).unwrap();
    assert_eq!(
        fake.calls
            .borrow()
            .iter()
            .filter(|m| **m == "putKind")
            .count(),
        2
    );
    drop(slots);
    let mut relaunch = Slots::new(&fake);
    let saved = relaunch.read(login).unwrap();
    assert_eq!(saved.revision, login_rev);
    assert_eq!(saved.value.unwrap().as_str(), "synthetic-session");
    let newer = relaunch
        .replace(login, login_rev, Some("synthetic-renewed"))
        .unwrap();
    assert!(newer > login_rev);
    assert_eq!(
        relaunch.replace(login, login_rev, None).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    assert_eq!(relaunch.replace(login, newer, None).unwrap(), None);
    assert!(relaunch.read(login).unwrap().value.is_none());
    assert_eq!(relaunch.read(trust).unwrap().revision, trust_rev);
    assert_eq!(
        relaunch.replace(login, newer, None).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
}

#[test]
fn owner_denial_does_not_become_empty_or_disable_later_attempts() {
    let fake = Fake::default();
    let login = kind("login").unwrap();
    let mut slots = Slots::new(&fake);
    fake.deny_kind.set(true);
    assert!(matches!(slots.read(login), Err(e) if e.kind()==io::ErrorKind::PermissionDenied));
    assert_eq!(*fake.calls.borrow(), ["putKind"]);
    fake.deny_kind.set(false);
    assert!(slots.read(login).unwrap().value.is_none());
    assert_eq!(*fake.calls.borrow(), ["putKind", "putKind", "find"]);
}

#[test]
fn write_needs_valid_readback_and_unrecognized_slot_is_rejected() {
    let fake = Fake::default();
    let mut slots = Slots::new(&fake);
    fake.corrupt_read.set(true);
    assert_eq!(
        slots
            .replace(kind("login").unwrap(), None, Some("synthetic"))
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
    assert!(kind("other").is_err());
}

#[test]
fn denied_first_trust_write_is_distinct_from_a_committed_anchor() {
    let fake = Fake::default();
    let mut slots = Slots::new(&fake);
    let trust = kind("trust").unwrap();
    for (code, expected) in [
        (-3963, io::ErrorKind::PermissionDenied),
        (-3970, io::ErrorKind::NotConnected),
        (-99999, io::ErrorKind::Other),
    ] {
        fake.write_error.set(Some(code));
        assert_eq!(
            slots
                .replace(trust, None, Some("synthetic-certificate"))
                .unwrap_err()
                .kind(),
            expected
        );
        let rechecked = slots.read(trust).unwrap();
        assert!(rechecked.revision.is_none() && rechecked.value.is_none());
    }
    fake.write_error.set(None);
    let confirmed = slots
        .replace(trust, None, Some("synthetic-certificate"))
        .unwrap();
    assert!(confirmed.is_some());
    assert_eq!(slots.read(trust).unwrap().revision, confirmed);
}

#[test]
fn explicit_forget_clears_an_acknowledged_by_db_but_unconfirmed_login_only() {
    let fake = Fake::default();
    let mut slots = Slots::new(&fake);
    let login = kind("login").unwrap();
    let trust = kind("trust").unwrap();
    let trust_revision = slots.replace(trust, None, Some("synthetic-trust")).unwrap();
    fake.lose_next_readback.set(true);
    assert_eq!(
        slots
            .replace(login, None, Some("synthetic-remembered"))
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotConnected
    );
    // A reconnect reconstructs the schema cache, not the caller's stale revision.
    drop(slots);
    let mut reconnected = Slots::new(&fake);
    assert_eq!(
        reconnected.replace(login, None, None).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    reconnected.forget_login().unwrap();
    assert!(reconnected.read(login).unwrap().value.is_none());
    assert_eq!(reconnected.read(trust).unwrap().revision, trust_revision);
    reconnected.forget_login().unwrap(); // Explicit Forget on a confirmed empty slot is idempotent.
}

#[test]
fn scoped_forget_never_deletes_a_different_current_login() {
    let fake = Fake::default();
    let mut slots = Slots::new(&fake);
    let login = kind("login").unwrap();
    let revision = slots
        .replace(login, None, Some("different-account"))
        .unwrap();
    assert!(!slots
        .forget_login_if(|value| Ok(value == "old-account"))
        .unwrap());
    assert_eq!(slots.read(login).unwrap().revision, revision);
    assert!(!fake.calls.borrow().contains(&"del"));
    assert!(slots
        .forget_login_if(|value| Ok(value == "different-account"))
        .unwrap());
    assert!(slots.read(login).unwrap().value.is_none());
}
