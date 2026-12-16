//! Synthetic storage qualification from the installed Media Test native identity.
use crate::native_db8::{reference, valid_id, Api, Bus, DB};
use crate::runtime::APP_ID;
use serde_json::{json, Value};
const KIND: &str = "com.github.depius.uxphotos.mediatest.ls2probe:1";
const HELPER: &str = "com.github.depius.uxphotos.mediatest.storage";
const PEER: &str = "com.github.depius.uxphotos.mediatest.db8peer";
const NATIVE_PEER: &str = "com.github.depius.uxphotos.storagepeer";
const QUALIFICATION_KINDS: [&str; 2] = [
    "com.github.depius.uxphotos.mediatest.ls2qualify.trust:1",
    "com.github.depius.uxphotos.mediatest.ls2qualify.login:1",
];

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Stage {
    Lifecycle,
    Seed,
    Read,
    Peer,
    Cleanup,
}

fn readback(bus: &Bus<'_>, query: &Value, id: &Value, rev: u64, value: &str) -> Result<(), String> {
    let found = bus.db("find", json!({"query":query}))?;
    if found["results"]
        .as_array()
        .is_some_and(|rows| rows.len() == 1)
        && found["next"].is_null()
        && found["results"][0]["_kind"] == KIND
        && found["results"][0]["_id"] == *id
        && found["results"][0]["_rev"] == rev
        && found["results"][0]["slot"] == "trust"
        && found["results"][0]["value"] == value
    {
        Ok(())
    } else {
        Err("DB8 readback did not match the written synthetic record".into())
    }
}

fn direct(bus: &Bus<'_>) -> Result<(), String> {
    bus.db(
        "putKind",
        json!({"id":KIND, "owner":APP_ID, "private":true, "sync":false,
        "indexes":[{"name":"slot", "props":[{"name":"slot"}]}]}),
    )?;
    let result = (|| {
        let query =
            json!({"from":KIND, "where":[{"prop":"slot","op":"=","val":"trust"}],"limit":2});
        let created = bus.db(
            "put",
            json!({"objects":[{
                "_kind":KIND, "slot":"trust", "value":"native-ls2-fixture-created"
            }]}),
        )?;
        let (id, rev) = reference(&created)?;
        readback(bus, &query, id, rev, "native-ls2-fixture-created")?;
        let updated = bus.db("put", json!({"objects":[{
            "_kind":KIND, "_id":id, "_rev":rev, "slot":"trust", "value":"native-ls2-fixture-updated"
        }]}))?;
        let (updated_id, updated_rev) = reference(&updated)?;
        if updated_id != id || updated_rev <= rev {
            return Err("DB8 update did not advance the original record revision".into());
        }
        readback(bus, &query, id, updated_rev, "native-ls2-fixture-updated")?;
        report(
            "independent JS peer DB8 denial",
            bus.call(PEER, "qualify", json!({"test":"direct"})),
        );
        readback(bus, &query, id, updated_rev, "native-ls2-fixture-updated")?;
        let removed = bus.db("del", json!({"ids":[id]}))?;
        if removed["results"]
            .as_array()
            .is_none_or(|rows| rows.len() != 1 || rows[0]["id"] != *id)
            || !bus.db("find", json!({"query":query}))?["results"]
                .as_array()
                .is_some_and(Vec::is_empty)
        {
            return Err("DB8 delete readback failed".into());
        }
        Ok(())
    })();
    let cleanup = bus.db("delKind", json!({"id":KIND}));
    if let Err(error) = cleanup {
        eprintln!("Direct DB8 synthetic cleanup: {error}");
        return result.and(Err(error));
    }
    result
}

fn report(label: &str, result: Result<Value, String>) {
    match result {
        Ok(reply) => {
            // Only emit bounded status fields from the two fixed diagnostic endpoints.
            let status = reply["status"].as_str().filter(|s| {
                s.len() <= 48 && s.bytes().all(|c| c.is_ascii_lowercase() || c == b'-')
            });
            println!(
                "{label}: returnValue={:?} status={status:?}",
                reply["returnValue"].as_bool()
            );
        }
        Err(error) => println!("{label}: {error}"),
    }
}

struct Record {
    id: Value,
    revision: u64,
    value: Option<String>,
}

fn query(kind: &str) -> Value {
    json!({"from":kind, "where":[{"prop":"slot","op":"=","val":"probe"}], "limit":2})
}

fn snapshot(bus: &Bus<'_>, kind: &str) -> Result<Option<Record>, String> {
    let reply = bus.db("find", json!({"query":query(kind)}))?;
    let rows = reply["results"]
        .as_array()
        .ok_or("Malformed qualification rows")?;
    if !reply["next"].is_null() || rows.len() > 1 {
        return Err("Non-unique qualification slot".into());
    }
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    if row["_kind"] != kind || row["slot"] != "probe" || !valid_id(&row["_id"]) {
        return Err("Unexpected qualification record".into());
    }
    let value = match row.get("value") {
        Some(Value::Null) => None,
        Some(Value::String(value))
            if value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
        {
            Some(value.clone())
        }
        _ => return Err("Invalid synthetic qualification value".into()),
    };
    let revision = row["_rev"]
        .as_u64()
        .filter(|rev| *rev > 0)
        .ok_or("Invalid qualification revision")?;
    Ok(Some(Record {
        id: row["_id"].clone(),
        revision,
        value,
    }))
}

fn replace(
    bus: &Bus<'_>,
    kind: &str,
    before: Option<&Record>,
    value: Option<&str>,
) -> Result<Record, String> {
    let mut object = json!({"_kind":kind, "slot":"probe", "value":value});
    if let Some(before) = before {
        object["_id"] = before.id.clone();
        object["_rev"] = json!(before.revision);
    }
    let reply = bus.db("put", json!({"objects":[object]}))?;
    let (id, revision) = reference(&reply)?;
    if before.is_some_and(|before| *id != before.id || revision <= before.revision) {
        return Err("Invalid revision-checked replacement".into());
    }
    let stored = snapshot(bus, kind)?.ok_or("Missing qualification readback")?;
    if stored.id != *id || stored.revision != revision || stored.value.as_deref() != value {
        return Err("Qualification readback mismatch".into());
    }
    Ok(stored)
}

fn owner(bus: &Bus<'_>, stage: Stage) -> Result<(), String> {
    let mut verified = true;
    for kind in QUALIFICATION_KINDS {
        let operation = (|| -> Result<(), String> {
            if stage == Stage::Seed {
                bus.db(
                    "putKind",
                    json!({"id":kind, "owner":APP_ID, "private":true, "sync":false,
                    "indexes":[{"name":"slot", "props":[{"name":"slot"}]}]}),
                )?;
            }
            // Cleanup is idempotent and only ever removes these reserved synthetic kinds.
            if stage == Stage::Cleanup {
                let info = bus.call(DB, "find", json!({"query":query(kind)}))?;
                if info["returnValue"] == false && info["errorCode"] == -3970 {
                    println!("{kind} already clean");
                    return Ok(());
                }
            }
            let before = snapshot(bus, kind)?;
            let record = match stage {
                Stage::Seed => {
                    if before.is_some() {
                        return Err(
                            "Qualification record already exists; clean up before reseeding".into(),
                        );
                    }
                    let mut random = [0; 32];
                    getrandom::getrandom(&mut random).map_err(|error| error.to_string())?;
                    replace(bus, kind, None, Some(&hex(&random)))?
                }
                Stage::Read => before.ok_or("Missing qualification record")?,
                Stage::Cleanup => {
                    if let Some(before) = before.as_ref().filter(|record| record.value.is_some()) {
                        let deleted = replace(bus, kind, Some(before), None)?;
                        println!("{kind} tombstone verified revision={}", deleted.revision);
                    }
                    bus.db("delKind", json!({"id":kind}))?;
                    println!("{kind} cleaned");
                    return Ok(());
                }
                _ => unreachable!(),
            };
            let value = record.value.ok_or("Unexpected qualification tombstone")?;
            let digest = ring::digest::digest(&ring::digest::SHA256, value.as_bytes());
            println!(
                "{kind} revision={} sha256={}",
                record.revision,
                hex(digest.as_ref())
            );
            Ok(())
        })();
        if let Err(error) = operation {
            eprintln!("{kind}: {error}");
            verified = false;
        }
    }
    if verified {
        Ok(())
    } else {
        Err("Native DB8 qualification stage incomplete".into())
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn independent_peer(api: &Api) -> Result<(), String> {
    // Both names are fixed to disposable UxPhotos qualification packages.
    // A mistakenly granted handle is closed immediately without dispatching a request.
    let name_denied =
        match Bus::connect(api, APP_ID, false) {
            Ok(_) => return Err(
                "The independent native peer unexpectedly obtained the fixture owner's LS2 name"
                    .into(),
            ),
            Err(error) if error == "LSRegister failed (LS2 code -1027)" => {
                println!("Independent native registration of the fixture owner name denied");
                true
            }
            Err(error) => {
                println!("Foreign name rejection inconclusive: {error}");
                false
            }
        };
    let bus = Bus::connect(api, NATIVE_PEER, false)?;
    let mut verified = name_denied;
    for kind in QUALIFICATION_KINDS {
        for (method, body) in [
            ("find", json!({"query":query(kind)})),
            (
                "merge",
                json!({"query":query(kind), "props":{"value":"native-peer-synthetic"}}),
            ),
            ("del", json!({"query":query(kind)})),
        ] {
            match bus.call(DB, method, body) {
                Ok(reply) => {
                    let denied = reply["returnValue"] == false
                        && matches!(reply["errorCode"].as_i64(), Some(-3963 | -3999));
                    let filtered = reply["returnValue"] == true
                        && if method == "find" {
                            reply["results"].as_array().is_some_and(Vec::is_empty)
                                && reply["next"].is_null()
                        } else {
                            reply["count"].as_i64() == Some(0)
                        };
                    println!(
                        "{kind}: native peer {method} {}",
                        if denied {
                            "denied"
                        } else if filtered {
                            "filtered"
                        } else {
                            "unverified"
                        }
                    );
                    verified &= denied || filtered;
                }
                Err(error) => {
                    println!("{kind}: native peer {method}: {error}");
                    verified = false;
                }
            }
        }
    }
    crate::vault::backing_access();
    verified
        .then_some(())
        .ok_or_else(|| "Independent native DB8 isolation not established".into())
}

pub fn is_installed_peer() -> bool {
    std::env::current_exe().ok().and_then(|path| {
        path.parent()?
            .file_name()?
            .to_str()
            .map(|name| name == NATIVE_PEER)
    }) == Some(true)
}

pub fn run(stage: Stage) -> Result<(), String> {
    let uid = unsafe { libc::geteuid() };
    let path = std::env::current_exe().map_err(|err| err.to_string())?;
    let name = if stage == Stage::Peer {
        NATIVE_PEER
    } else {
        APP_ID
    };
    if uid == 0
        || uid != unsafe { libc::getuid() }
        || path.file_name().and_then(|v| v.to_str()) != Some("uxphotos.bin")
        || path
            .parent()
            .and_then(std::path::Path::file_name)
            .and_then(|v| v.to_str())
            != Some(name)
    {
        return Err("Use the corresponding installed fixture executable under its ordinary unprivileged Jailer profile".into());
    }
    println!(
        "Native LS2 storage fixture {name} uid={uid} executable={}",
        path.display()
    );
    let api = Api::load()?;
    if stage == Stage::Peer {
        return independent_peer(&api);
    }
    if stage != Stage::Lifecycle {
        let bus = Bus::connect(&api, APP_ID, false)?;
        return owner(&bus, stage);
    }
    for (public, label) in [
        (false, "LSRegister default/private"),
        (true, "LSRegisterPubPriv public"),
    ] {
        let bus = match Bus::connect(&api, APP_ID, public) {
            Ok(bus) => bus,
            Err(error) => {
                println!("{label}: {error}");
                continue;
            }
        };
        println!("{label}: registered and attached");
        match direct(&bus) {
            Ok(()) => println!("Direct DB8: synthetic create, read, update and delete verified"),
            Err(error) => println!("Direct DB8: {error}"),
        }
        report("Native LS2 helper", bus.call(HELPER, "qualify", json!({})));
        report(
            "Independent JS peer helper denial",
            bus.call(PEER, "qualify", json!({"test":"helper"})),
        );
    }
    println!(
        "Fixture complete. Launch integrity and session confidentiality require separate evidence."
    );
    Ok(())
}
