use crate::{
    explore::{local_day, Album, MapDate, MapFilters, PlaceGrouping},
    model::{Collection, Item, SortOrder, Space},
    synology::{Error, Page},
    work::Source,
};
use chrono::{Datelike, NaiveDate};
use rusqlite::{params, Connection, ErrorCode, OpenFlags, OptionalExtension, Row, Transaction};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const RECONCILE: u64 = 30 * 60;
pub(crate) const PAGE: usize = 72;

pub fn path(directory: &Path, server: &str, user: &str) -> PathBuf {
    let identity = format!("{server}\0{user}");
    let hash = ring::digest::digest(&ring::digest::SHA256, identity.as_bytes());
    directory.join(format!(
        "index-{}.sqlite3",
        hash.as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    ))
}

fn time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn configure(db: &Connection) -> rusqlite::Result<()> {
    db.busy_timeout(Duration::from_millis(650))?;
    db.execute_batch(
        "PRAGMA cache_size=-4096; PRAGMA temp_store=FILE; PRAGMA trusted_schema=OFF;",
    )?;
    use rusqlite::functions::FunctionFlags;
    for arity in [1, 2] {
        db.create_scalar_function(
            "uxphotos_place",
            arity,
            FunctionFlags::SQLITE_UTF8
                | FunctionFlags::SQLITE_DETERMINISTIC
                | FunctionFlags::SQLITE_INNOCUOUS,
            move |context| {
                #[derive(serde::Deserialize)]
                struct GeoOnly {
                    geo: Option<crate::explore::Location>,
                }
                let payload: String = context.get(0)?;
                let grouping = if arity == 1 {
                    PlaceGrouping::Detailed
                } else {
                    match context.get::<u8>(1)? {
                        1 => PlaceGrouping::Cities,
                        2 => PlaceGrouping::Countries,
                        _ => PlaceGrouping::Detailed,
                    }
                };
                Ok(serde_json::from_str::<GeoOnly>(&payload)
                    .ok()
                    .and_then(|item| item.geo)
                    .map(|location| location.group_key(grouping) as i64))
            },
        )?;
    }
    db.create_collation("natural_name", |a, b| {
        crate::model::natural_cmp(a.as_bytes(), b.as_bytes())
    })
}

fn open_write(path: &Path) -> rusqlite::Result<Connection> {
    if path.exists() {
        let meta =
            fs::symlink_metadata(path).map_err(|_| rusqlite::Error::InvalidPath(path.into()))?;
        if !meta.is_file() {
            return Err(rusqlite::Error::InvalidPath(path.into()));
        }
    } else {
        let mut options = fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
            .open(path)
            .map_err(|_| rusqlite::Error::InvalidPath(path.into()))?;
    }
    let db = open_database(path, OpenFlags::SQLITE_OPEN_READ_WRITE, path)?;
    configure(&db)?;
    let schema: i32 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if schema == 0 {
        db.execute_batch("BEGIN IMMEDIATE;
        CREATE TABLE IF NOT EXISTS media(scope INTEGER,id INTEGER,album INTEGER,kind INTEGER,captured INTEGER,
            year INTEGER, month INTEGER, day INTEGER, x REAL, y REAL,
            name TEXT NOT NULL, payload TEXT NOT NULL, epoch INTEGER NOT NULL,
            PRIMARY KEY(scope,id,album));
        CREATE INDEX IF NOT EXISTS media_date ON media(month,day,year,scope,captured);
        CREATE INDEX IF NOT EXISTS media_geo ON media(x,y,scope) WHERE x IS NOT NULL;
        CREATE TABLE IF NOT EXISTS scan(scope INTEGER, album INTEGER, cursor INTEGER, epoch INTEGER, done INTEGER,
            checked INTEGER, PRIMARY KEY(scope,album));
        PRAGMA user_version=3;
        COMMIT;")?;
    } else if matches!(schema, 1 | 2) {
        db.execute_batch(
            "BEGIN IMMEDIATE; UPDATE scan SET cursor=0,done=1,checked=0; DROP INDEX IF EXISTS media_place_key; PRAGMA user_version=3; COMMIT;",
        )?;
    } else if schema != 3 {
        return Err(rusqlite::Error::InvalidQuery);
    }
    db.execute_batch("CREATE TABLE IF NOT EXISTS album_list(scope INTEGER,id INTEGER,title TEXT NOT NULL, PRIMARY KEY(scope,id));
        CREATE TABLE IF NOT EXISTS subject_member(scope INTEGER, subject INTEGER, generation INTEGER, id INTEGER,
            PRIMARY KEY(scope,subject,generation,id));
        CREATE INDEX IF NOT EXISTS media_album ON media(scope,album,captured);
        CREATE INDEX IF NOT EXISTS media_capture_day ON media((year*10000+month*100+day));
        DROP INDEX IF EXISTS media_place;
        CREATE INDEX IF NOT EXISTS media_places_detail ON media(scope, uxphotos_place(payload,0)) WHERE x IS NOT NULL AND album=0;
        CREATE INDEX IF NOT EXISTS media_places_city ON media(scope, uxphotos_place(payload,1)) WHERE x IS NOT NULL AND album=0;
        CREATE INDEX IF NOT EXISTS media_places_country ON media(scope, uxphotos_place(payload,2)) WHERE x IS NOT NULL AND album=0;")?;
    let _ = db.pragma_update(None, "journal_mode", "WAL");
    db.execute_batch("PRAGMA synchronous=NORMAL; PRAGMA wal_autocheckpoint=256; PRAGMA journal_size_limit=8388608;")?;
    Ok(db)
}

fn open_recover(path: &Path) -> rusqlite::Result<Connection> {
    match open_write(path) {
        Err(rusqlite::Error::SqliteFailure(code, _))
            if matches!(
                code.code,
                ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase
            ) =>
        {
            let bad = path.with_extension("damaged");
            let _ = fs::remove_file(&bad);
            fs::rename(path, &bad).map_err(|_| rusqlite::Error::InvalidPath(path.into()))?;
            for suffix in ["-wal", "-shm"] {
                let mut sidecar = path.as_os_str().to_os_string();
                sidecar.push(suffix);
                let _ = fs::remove_file(sidecar);
            }
            open_write(path)
        }
        result => result,
    }
}

fn open_read(path: &Path) -> rusqlite::Result<Connection> {
    open_read_for(path, path)
}

fn open_read_for(path: &Path, storage: &Path) -> rusqlite::Result<Connection> {
    if !fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file()) {
        return Err(rusqlite::Error::InvalidPath(path.into()));
    }
    let db = open_database(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        storage,
    )?;
    configure(&db)?;
    Ok(db)
}

fn open_database(path: &Path, flags: OpenFlags, _storage: &Path) -> rusqlite::Result<Connection> {
    let flags = flags | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    #[cfg(target_os = "linux")]
    if crate::storage::logical_path(_storage).is_some() {
        let vfs = crate::storage::sqlite_vfs()
            .ok_or_else(|| rusqlite::Error::InvalidPath(path.into()))?;
        return Connection::open_with_flags_and_vfs(path, flags, vfs);
    }
    Connection::open_with_flags(path, flags)
}

// Invoked after account authentication, on the index worker. A SQLite snapshot includes any
// committed WAL data, and the account-specific filename is identical in both storage roots.
fn recover_index(path: &Path, old: &Path, current: &dyn Fn() -> bool) -> rusqlite::Result<bool> {
    let invalid = |path: &Path| rusqlite::Error::InvalidPath(path.into());
    if path.exists()
        || path.with_extension("imported").exists()
        || !old.parent().is_some_and(crate::runtime::existing_private)
        || !fs::symlink_metadata(old).is_ok_and(|info| info.is_file())
        || !current()
    {
        return Ok(false);
    }
    let db = open_read_for(old, path)?;
    let version: u8 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if !matches!(version, 1..=3) {
        return Ok(false);
    }
    let mut nonce = [0; 8];
    getrandom::getrandom(&mut nonce).map_err(|_| invalid(path))?;
    let snapshot = path.with_extension(format!("migration-{:016x}", u64::from_ne_bytes(nonce)));
    let mut create = fs::OpenOptions::new();
    create.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        create.mode(0o600);
    }
    drop(create.open(&snapshot).map_err(|_| invalid(&snapshot))?);
    let result = (|| {
        let name = snapshot.to_str().ok_or_else(|| invalid(&snapshot))?;
        db.execute("VACUUM INTO ?1", [name])?;
        let check = open_read(&snapshot)?;
        let integrity: String = check.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
        if integrity != "ok" || !current() {
            return Ok(false);
        }
        drop(check);
        fs::OpenOptions::new()
            .write(true)
            .open(&snapshot)
            .and_then(|file| file.sync_all())
            .map_err(|_| invalid(&snapshot))?;
        fs::hard_link(&snapshot, path).map_err(|_| invalid(path))?;
        crate::runtime::save_private(&path.with_extension("imported"), b"index migrated\n")
            .map_err(|_| invalid(path))?;
        Ok(true)
    })();
    let _ = fs::remove_file(snapshot);
    result
}

fn write_batch(
    tx: &Transaction<'_>,
    scope: Space,
    album: u64,
    epoch: u64,
    items: &[Item],
) -> rusqlite::Result<()> {
    let mut statement=tx.prepare_cached("INSERT INTO media VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
        ON CONFLICT(scope,id,album) DO UPDATE SET kind=excluded.kind,captured=excluded.captured,year=excluded.year,
        month=excluded.month,day=excluded.day,x=excluded.x,y=excluded.y,name=excluded.name,payload=excluded.payload,epoch=excluded.epoch")?;
    for item in items.iter().filter(|item| item.kind.media()) {
        let date = item.captured.and_then(local_day);
        let geo = item.geo.as_ref().map(|loc| loc.project());
        let payload = serde_json::to_string(item)
            .map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))?;
        statement.execute(params![
            scope as u8,
            item.id,
            album,
            u8::from(item.kind == crate::model::Kind::Video),
            item.captured,
            date.map(|d| d.year()),
            date.map(|d| d.month()),
            date.map(|d| d.day()),
            geo.map(|p| p.0),
            geo.map(|p| p.1),
            item.title.to_lowercase(),
            payload,
            epoch
        ])?;
    }
    Ok(())
}

fn scan_lane(
    db: &mut Connection,
    source: &Source,
    scope: Space,
    album: u64,
    force: bool,
    current: &dyn Fn() -> bool,
    progress: &dyn Fn(),
) -> Result<(), Error> {
    let key = scope as u8;
    let state: Option<(usize, u64, bool, u64)> = db
        .query_row(
            "SELECT cursor,epoch,done,checked FROM scan WHERE scope=?1 AND album=?2",
            params![key, album],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(|_| Error::Invalid)?;
    if !force
        && state
            .is_some_and(|(_, _, done, checked)| done && time().saturating_sub(checked) < RECONCILE)
    {
        crate::runtime::log(
            "cache",
            &format!(
                "Metadata lane scope={scope:?} album_lane={} reuse=true page_requests=0",
                album != 0
            ),
        );
        return Ok(());
    }
    let (mut offset, epoch) = state.filter(|(_, _, done, _)| !*done).map_or_else(
        || {
            (
                0,
                state.map_or(1, |(_, epoch, _, _)| epoch.saturating_add(1)),
            )
        },
        |(offset, epoch, _, _)| (offset, epoch),
    );
    let collection = if album != 0 || scope == Space::Received {
        Collection::Album(album)
    } else {
        Collection::Timeline
    };
    let mut pages = 0;
    while current() {
        pages += 1;
        let page = match source.discovery_page(scope, collection, offset, current) {
            Err(Error::Dsm(801) | Error::Permission | Error::Unsupported) => {
                let tx = db.transaction().map_err(|_| Error::Invalid)?;
                tx.execute(
                    "DELETE FROM media WHERE scope=?1 AND album=?2",
                    params![key, album],
                )
                .map_err(|_| Error::Invalid)?;
                tx.execute(
                    "INSERT OR REPLACE INTO scan VALUES (?1,?2,0,?3,1,?4)",
                    params![key, album, epoch, time()],
                )
                .map_err(|_| Error::Invalid)?;
                tx.commit().map_err(|_| Error::Invalid)?;
                return Ok(());
            }
            result => result?,
        };
        if !current() {
            break;
        }
        let next = page.next;
        if next.is_some_and(|cursor| cursor <= offset) {
            return Err(Error::Invalid);
        }
        let tx = db.transaction().map_err(|_| Error::Invalid)?;
        write_batch(&tx, scope, album, epoch, &page.items).map_err(|_| Error::Invalid)?;
        if next.is_none() {
            tx.execute(
                "DELETE FROM media WHERE scope=?1 AND album=?2 AND epoch<>?3",
                params![key, album, epoch],
            )
            .map_err(|_| Error::Invalid)?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO scan VALUES (?1,?2,?3,?4,?5,?6)",
            params![key, album, next.unwrap_or(0), epoch, next.is_none(), time()],
        )
        .map_err(|_| Error::Invalid)?;
        tx.commit().map_err(|_| Error::Invalid)?;
        progress();
        let Some(next) = next else {
            crate::runtime::log(
                "cache",
                &format!(
                    "Metadata lane scope={scope:?} album_lane={} reuse=false page_requests={pages}",
                    album != 0
                ),
            );
            return Ok(());
        };
        offset = next;
        std::thread::sleep(Duration::from_millis(15));
    }
    Err(Error::Cancelled)
}

pub fn synchronize(
    path: &Path,
    source: &Source,
    force: bool,
    selection: MapFilters,
    current: &dyn Fn() -> bool,
    progress: &dyn Fn(),
) -> Result<(), Error> {
    if !current() {
        return Err(Error::Cancelled);
    }
    let opening = std::time::Instant::now();
    if crate::sdl::TV && crate::runtime::tv_persistent_path(path) {
        if let Some(name) = path.file_name() {
            let previous = std::path::Path::new("/tmp")
                .join(crate::runtime::APP_ID)
                .join(name);
            match recover_index(path, &previous, current) {
                Ok(true) => {
                    crate::runtime::log("cache", "Authenticated metadata snapshot migrated")
                }
                Ok(false) => {}
                Err(_) => crate::runtime::log("cache", "Prior metadata snapshot unavailable"),
            }
        }
    }
    if !current() {
        return Err(Error::Cancelled);
    }
    let warm = path.is_file();
    let mut db = open_recover(path).map_err(|_| Error::Invalid)?;
    crate::runtime::log(
        "cache",
        &format!(
            "Metadata database warm={warm} open_ms={:.2}",
            opening.elapsed().as_secs_f64() * 1000.0
        ),
    );
    let mut error = None;
    if let Some((scope, id, generation)) = selection.subject {
        if let Err(failure) =
            scan_subject(&mut db, source, scope, id, generation, current, progress)
        {
            if failure == Error::Cancelled {
                return Err(failure);
            }
            error = Some(failure);
        }
    }
    if let Some((scope, id)) = selection
        .album
        .filter(|(scope, _)| *scope != Space::Received)
    {
        if let Err(failure) = scan_lane(&mut db, source, scope, id, force, current, progress) {
            if failure == Error::Cancelled {
                return Err(failure);
            }
            error = Some(failure);
        }
    }
    for scope in [Space::Personal, Space::Shared] {
        if let Err(failure) = scan_lane(&mut db, source, scope, 0, force, current, progress) {
            if failure == Error::Cancelled {
                return Err(failure);
            }
            error = Some(failure);
        }
    }
    for scope in [Space::Personal, Space::Shared] {
        if let Err(failure) = catalog(&mut db, source, scope, current, progress) {
            if failure == Error::Cancelled {
                return Err(failure);
            }
            error = Some(failure);
        }
    }
    // Enumerate all permitted album IDs before reconciliation. Only process one
    // 72-item album page at a time and persist each album's media cursor.
    db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS authorized(album INTEGER PRIMARY KEY); DELETE FROM authorized;")
        .map_err(|_|Error::Invalid)?;
    let mut offset = 0;
    let mut complete = false;
    while current() {
        let page = match source.discovery_page(Space::Received, Collection::Albums, offset, current)
        {
            Ok(page) => page,
            Err(Error::Unsupported | Error::Dsm(801) | Error::Permission) => {
                complete = true;
                break;
            }
            Err(err) => {
                error = Some(err);
                break;
            }
        };
        for item in page.items {
            db.execute(
                "INSERT OR REPLACE INTO album_list VALUES(2,?1,?2)",
                params![item.id, item.title],
            )
            .map_err(|_| Error::Invalid)?;
            db.execute("INSERT OR IGNORE INTO authorized VALUES(?1)", [item.id])
                .map_err(|_| Error::Invalid)?;
            if let Err(err) = scan_lane(
                &mut db,
                source,
                Space::Received,
                item.id,
                force,
                current,
                progress,
            ) {
                if err == Error::Cancelled {
                    return Err(err);
                }
                error = Some(err);
            }
        }
        let Some(next) = page.next else {
            complete = true;
            break;
        };
        if next <= offset {
            return Err(Error::Invalid);
        }
        offset = next;
    }
    if complete && current() {
        let tx = db.transaction().map_err(|_| Error::Invalid)?;
        for (table, column) in [("media", "album"), ("scan", "album"), ("album_list", "id")] {
            tx.execute(&format!("DELETE FROM {table} WHERE scope=2 AND {column} NOT IN (SELECT album FROM authorized)"),[]).map_err(|_|Error::Invalid)?;
        }
        tx.commit().map_err(|_| Error::Invalid)?;
    }
    error.map_or(Ok(()), Err)
}

fn scan_subject(
    db: &mut Connection,
    source: &Source,
    scope: Space,
    id: u64,
    generation: u64,
    current: &dyn Fn() -> bool,
    progress: &dyn Fn(),
) -> Result<(), Error> {
    db.execute("DELETE FROM subject_member", [])
        .map_err(|_| Error::Invalid)?;
    let mut offset = 0;
    while current() {
        let page = source.discovery_page(scope, Collection::Subject(id), offset, current)?;
        let txn = db.transaction().map_err(|_| Error::Invalid)?;
        for item in page
            .items
            .iter()
            .filter(|row| row.kind.media() && row.space == scope)
        {
            txn.execute(
                "INSERT OR IGNORE INTO subject_member VALUES (?1,?2,?3,?4)",
                params![scope as u8, id, generation, item.id],
            )
            .map_err(|_| Error::Invalid)?;
        }
        txn.commit().map_err(|_| Error::Invalid)?;
        progress();
        let Some(next) = page.next else {
            return Ok(());
        };
        if next <= offset {
            return Err(Error::Invalid);
        }
        offset = next;
    }
    Err(Error::Cancelled)
}

fn catalog(
    db: &mut Connection,
    source: &Source,
    scope: Space,
    current: &dyn Fn() -> bool,
    progress: &dyn Fn(),
) -> Result<(), Error> {
    db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS album_refresh(id INTEGER PRIMARY KEY); DELETE FROM album_refresh;").map_err(|_|Error::Invalid)?;
    let mut offset = 0;
    while current() {
        let (items, next) = match source.discovery_page(scope, Collection::Albums, offset, current)
        {
            Ok(page) => (page.items, page.next),
            Err(Error::Unsupported | Error::Permission | Error::Dsm(801)) => (Vec::new(), None),
            Err(error) => return Err(error),
        };
        let tx = db.transaction().map_err(|_| Error::Invalid)?;
        for item in items {
            tx.execute("INSERT OR IGNORE INTO album_refresh VALUES(?1)", [item.id])
                .map_err(|_| Error::Invalid)?;
            tx.execute(
                "INSERT OR REPLACE INTO album_list VALUES(?1,?2,?3)",
                params![scope as u8, item.id, item.title],
            )
            .map_err(|_| Error::Invalid)?;
        }
        if next.is_none() {
            tx.execute("DELETE FROM album_list WHERE scope=?1 AND id NOT IN (SELECT id FROM album_refresh)",[scope as u8]).map_err(|_|Error::Invalid)?;
            for table in ["media", "scan"] {
                tx.execute(&format!("DELETE FROM {table} WHERE scope=?1 AND album<>0 AND album NOT IN (SELECT id FROM album_refresh)"),[scope as u8]).map_err(|_|Error::Invalid)?;
            }
        }
        tx.commit().map_err(|_| Error::Invalid)?;
        progress();
        let Some(next) = next else {
            return Ok(());
        };
        if next <= offset {
            return Err(Error::Invalid);
        }
        offset = next;
    }
    Err(Error::Cancelled)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Filter {
    Gallery {
        scope: Space,
        album: u64,
        videos: bool,
    },
    Place {
        scope: Space,
        id: u64,
    },
    Calendar {
        year: i32,
        month: u32,
        day: u32,
        shared: bool,
        videos: bool,
    },
    Cell {
        scope: Option<Space>,
        filters: MapFilters,
        column: i32,
        row: i32,
        columns: i32,
    },
}

const DEDUP: &str =
    "m.album=(SELECT MIN(k.album) FROM media k WHERE k.scope=m.scope AND k.id=m.id)";

fn map_predicate(filters: MapFilters) -> String {
    let membership = filters.album.map_or_else(
        || {
            if filters.place.is_some() {
                "m.album=0".to_owned()
            } else {
                DEDUP.to_owned()
            }
        },
        |(scope, id)| format!("m.scope={} AND m.album={id}", scope as u8),
    );
    let day_key = |date: NaiveDate| {
        i64::from(date.year()) * 10000 + i64::from(date.month()) * 100 + i64::from(date.day())
    };
    let date = match filters.date {
        MapDate::All => String::new(),
        MapDate::Year(year) => format!(" AND m.year={year}"),
        MapDate::Month(year, month) => format!(" AND m.year={year} AND m.month={month}"),
        MapDate::Range(start, end) => format!(
            " AND (m.year*10000+m.month*100+m.day) BETWEEN {} AND {}",
            day_key(start.min(end)),
            day_key(start.max(end))
        ),
    };
    let place = filters.place.map_or_else(String::new, |(scope, id)| {
        format!(
            " AND m.scope={} AND m.x IS NOT NULL AND uxphotos_place(m.payload,{})={id}",
            scope as u8,
            PlaceGrouping::from_key(id) as u8
        )
    });
    let subject = filters
        .subject
        .map_or_else(String::new, |(scope, id, generation)| {
            format!(
                " AND m.scope={} AND EXISTS (SELECT 1 FROM subject_member s
            WHERE s.scope=m.scope AND s.subject={id} AND s.generation={generation} AND s.id=m.id)",
                scope as u8
            )
        });
    format!("{membership}{place}{subject}{date}")
}

fn predicates(filter: Filter) -> (String, Vec<rusqlite::types::Value>) {
    use rusqlite::types::Value;
    let int = |v: i64| Value::Integer(v);
    match filter {
        Filter::Gallery {
            scope,
            album,
            videos,
        } => (
            format!(
                "m.scope=? AND m.album=? {}",
                if videos { "AND m.kind=1" } else { "" }
            ),
            vec![int(scope as i64), int(album as i64)],
        ),
        Filter::Place { scope, id } => (
            format!(
                "m.scope=? AND m.album=0 AND m.x IS NOT NULL AND uxphotos_place(m.payload,{})=?",
                PlaceGrouping::from_key(id) as u8
            ),
            vec![int(scope as i64), int(id as i64)],
        ),
        Filter::Calendar {
            year,
            month,
            day,
            shared,
            videos,
        } => (
            format!(
                "m.year=? AND m.month=? AND m.day=? AND {DEDUP} {} {}",
                if shared { "" } else { "AND m.scope=0" },
                if videos { "" } else { "AND m.kind=0" }
            ),
            vec![
                int(i64::from(year)),
                int(i64::from(month)),
                int(i64::from(day)),
            ],
        ),
        Filter::Cell {
            scope,
            filters,
            column,
            row,
            columns,
        } => {
            let columns = f64::from(columns);
            let left = (f64::from(column) - 0.5) / columns;
            let right = (f64::from(column) + 0.5) / columns;
            let lon = if column == 0 {
                "(m.x>=? OR m.x<?)"
            } else {
                "(m.x>=? AND m.x<?)"
            };
            let bounds = format!(
                "{lon} AND m.y>=? AND m.y<? AND {} {}",
                map_predicate(filters),
                if scope.is_some() { "AND m.scope=?" } else { "" }
            );
            let mut values = vec![
                Value::Real(left.rem_euclid(1.0)),
                Value::Real(right),
                Value::Real(f64::from(row) / columns),
                Value::Real(f64::from(row + 1) / columns),
            ];
            if let Some(scope) = scope {
                values.push(int(scope as i64));
            }
            (bounds, values)
        }
    }
}

fn item(row: &Row<'_>, source: &Source, current: &dyn Fn() -> bool) -> Option<Item> {
    let album = row.get::<_, u64>(0).ok()?;
    let mut item = serde_json::from_str::<Item>(&row.get::<_, String>(1).ok()?).ok()?;
    if item.space == Space::Received {
        item.image.as_mut()?.share = Some(source.indexed_share(album, current)?);
    }
    Some(item)
}

pub fn fill_locations(path: &Path, items: &mut [Item], current: &dyn Fn() -> bool) {
    if !items
        .iter()
        .any(|item| item.kind.media() && item.geo.is_none())
    {
        return;
    }
    let Ok(db) = open_read(path) else {
        return;
    };
    let Ok(mut query)=db.prepare("SELECT payload FROM media WHERE scope=?1 AND id=?2 AND (?1<>2 OR album=?3) AND x IS NOT NULL ORDER BY album LIMIT 1") else {return;};
    for item in items
        .iter_mut()
        .filter(|item| item.kind.media() && item.geo.is_none())
        .take_while(|_| current())
    {
        let album = item
            .image
            .as_ref()
            .and_then(|image| image.share.as_ref())
            .map_or(0, |share| share.album);
        if let Ok(payload) = query.query_row(params![item.space as u8, item.id, album], |row| {
            row.get::<_, String>(0)
        }) {
            if let Ok(known) = serde_json::from_str::<Item>(&payload) {
                item.geo = known.geo;
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct Years {
    pub starts: Vec<(i32, usize)>,
    pub complete: bool,
}

fn gallery_date(filter: Filter) -> (&'static str, &'static str) {
    if matches!(filter, Filter::Gallery { videos: false, .. }) {
        (
            "COALESCE(m.captured,json_extract(m.payload,'$.time'))",
            "COALESCE(m.year,CAST(strftime('%Y',json_extract(m.payload,'$.time'),'unixepoch','localtime') AS INTEGER))",
        )
    } else {
        ("m.captured", "m.year")
    }
}

pub fn gallery_years(path: &Path, filter: Filter, sort: SortOrder) -> Result<Years, Error> {
    let mut connection = open_read(path).map_err(|_| Error::Invalid)?;
    let db = connection.transaction().map_err(|_| Error::Invalid)?;
    let (bounds, values) = predicates(filter);
    let (_, year) = gallery_date(filter);
    let order = if sort == SortOrder::Oldest {
        "ASC"
    } else {
        "DESC"
    };
    let mut statement = db.prepare(&format!(
        "SELECT {year},COUNT(*) FROM media m WHERE {bounds} AND {year} IS NOT NULL GROUP BY 1 ORDER BY 1 {order}"
    )).map_err(|_| Error::Invalid)?;
    let mut starts = Vec::new();
    let mut offset = 0usize;
    let groups = statement
        .query_map(rusqlite::params_from_iter(values), |row| {
            Ok((row.get::<_, i32>(0)?, row.get::<_, usize>(1)?))
        })
        .map_err(|_| Error::Invalid)?;
    for group in groups {
        let (year, count) = group.map_err(|_| Error::Invalid)?;
        starts.push((year, offset));
        offset += count;
    }
    let lane = match filter {
        Filter::Gallery { scope, album, .. } => Some((scope, album)),
        Filter::Place { scope, .. } => Some((scope, 0)),
        _ => None,
    };
    let complete = match lane {
        Some((scope, album)) => db
            .query_row(
                "SELECT done FROM scan WHERE scope=?1 AND album=?2",
                params![scope as u8, album],
                |r| r.get::<_, bool>(0),
            )
            .optional()
            .map_err(|_| Error::Invalid)?
            .unwrap_or(false),
        None => true,
    };
    Ok(Years { starts, complete })
}

pub fn page(
    path: &Path,
    source: &Source,
    filter: Filter,
    sort: SortOrder,
    offset: usize,
    current: &dyn Fn() -> bool,
) -> Result<Page, Error> {
    page_slice(path, source, filter, sort, offset..offset + PAGE, current)
}

pub fn page_slice(
    path: &Path,
    source: &Source,
    filter: Filter,
    sort: SortOrder,
    window: std::ops::Range<usize>,
    current: &dyn Fn() -> bool,
) -> Result<Page, Error> {
    let db = open_read(path).map_err(|_| Error::Invalid)?;
    let (bounds, mut values) = predicates(filter);
    let (date, _) = gallery_date(filter);
    let order = match sort {
        SortOrder::Oldest => format!("{date} IS NULL,{date} ASC"),
        SortOrder::Newest => format!("{date} IS NULL,{date} DESC"),
        SortOrder::NameAsc => "m.name COLLATE natural_name ASC".into(),
        SortOrder::NameDesc => "m.name COLLATE natural_name DESC".into(),
    };
    values.push((window.len() as i64).into());
    values.push((window.start as i64).into());
    let mut statement=db.prepare(&format!("SELECT m.album,m.payload FROM media m WHERE {bounds} ORDER BY {order},m.scope,m.id LIMIT ? OFFSET ?"))
        .map_err(|_|Error::Invalid)?;
    let mut rows = statement
        .query(rusqlite::params_from_iter(values))
        .map_err(|_| Error::Invalid)?;
    let mut items = Vec::new();
    let mut returned = 0;
    while current() {
        let Some(row) = rows.next().map_err(|_| Error::Invalid)? else {
            break;
        };
        returned += 1;
        if let Some(item) = item(row, source, current) {
            items.push(item);
        }
    }
    Ok(Page {
        items,
        next: (returned == window.len()).then_some(window.end),
        total: None,
    })
}

pub fn places(
    path: &Path,
    scope: Space,
    grouping: PlaceGrouping,
    offset: usize,
    current: &dyn Fn() -> bool,
) -> Result<Page, Error> {
    if !path.is_file() || scope == Space::Received {
        return Ok(Page {
            items: Vec::new(),
            next: None,
            total: None,
        });
    }
    let db = open_read(path).map_err(|_| Error::Invalid)?;
    if !db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='media')",
            [],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|_| Error::Invalid)?
    {
        return Ok(Page {
            items: Vec::new(),
            next: None,
            total: None,
        });
    }
    let mut statement = db
        .prepare(&format!(
            "WITH grouped AS (
            SELECT uxphotos_place(payload,{}) AS place, MAX(id) AS example, COUNT(*) AS photos
            FROM media WHERE scope=?1 AND album=0 AND x IS NOT NULL
            GROUP BY place ORDER BY photos DESC,place LIMIT ?2 OFFSET ?3
        )
        SELECT m.payload,g.photos FROM grouped g JOIN media m
        ON m.scope=?1 AND m.album=0 AND m.id=g.example
        ORDER BY g.photos DESC,g.place",
            grouping as u8
        ))
        .map_err(|_| Error::Invalid)?;
    let mut rows = statement
        .query(params![scope as u8, PAGE + 1, offset])
        .map_err(|_| Error::Invalid)?;
    let mut items = Vec::new();
    while current() {
        let Some(row) = rows.next().map_err(|_| Error::Invalid)? else {
            break;
        };
        if items.len() == PAGE {
            return Ok(Page {
                items,
                next: Some(offset + PAGE),
                total: None,
            });
        }
        let payload: String = row.get(0).map_err(|_| Error::Invalid)?;
        let mut item: Item = serde_json::from_str(&payload).map_err(|_| Error::Invalid)?;
        let Some(geo) = &item.geo else {
            continue;
        };
        item.id = geo.group_key(grouping);
        item.title = geo.group_title(grouping);
        item.kind = crate::model::Kind::Place;
        item.count = row.get(1).ok();
        items.push(item);
    }
    Ok(Page {
        total: Some(offset + items.len()),
        items,
        next: None,
    })
}
#[derive(Default)]
pub struct Summary {
    pub total: usize,
    pub geographic: usize,
    pub size: u64,
    pub memories: Vec<(i32, usize, Item)>,
    pub locations: Vec<Point>,
    pub fit: Vec<(f64, f64)>,
    pub albums: Vec<Album>,
    pub album_total: usize,
    pub dates: Vec<(i32, u32)>,
    pub matches: (usize, usize),
    pub route: Vec<Vec<(f64, f64)>>,
}

pub struct Point {
    pub center: (f64, f64),
    pub count: usize,
    pub cover: Item,
    pub filter: Filter,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Query {
    pub date: NaiveDate,
    pub shared: bool,
    pub videos: bool,
    pub memories: bool,
    pub sharing_validated: bool,
    pub map: Option<MapQuery>,
}

#[derive(Clone, Copy, PartialEq)]
pub struct MapQuery {
    pub camera: crate::explore::Camera,
    pub viewport: crate::geometry::Rect,
    pub scope: Option<Space>,
    pub filters: MapFilters,
    pub album_page: usize,
}

pub fn summary(
    path: &Path,
    source: &Source,
    query: Query,
    current: &dyn Fn() -> bool,
) -> rusqlite::Result<Summary> {
    let db = open_read(path)?;
    let mut result = Summary {
        size: fs::metadata(path).map_or(0, |m| m.len()),
        ..Summary::default()
    };
    let visibility = if query.sharing_validated {
        ""
    } else {
        "AND m.scope=0"
    };
    (result.total, result.geographic) = db.query_row(
        &format!("SELECT count(*),count(x) FROM media m WHERE {DEDUP} {visibility}"),
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let shared = if query.shared && query.sharing_validated {
        ""
    } else {
        "AND m.scope=0"
    };
    let videos = if query.videos { "" } else { "AND m.kind=0" };
    let calendar = format!("m.month=?1 AND m.day=?2 AND m.year<?3 {shared} {videos} AND {DEDUP}");
    if query.memories {
        let date = params![query.date.month(), query.date.day(), query.date.year()];
        let mut years=db.prepare(&format!("SELECT m.year,count(*) FROM media m WHERE {calendar} GROUP BY m.year ORDER BY m.year DESC"))?;
        let mut matched = years.query(date)?;
        while let Some(row) = matched.next()? {
            if !current() {
                break;
            }
            let year = row.get::<_, i32>(0)?;
            let count = row.get::<_, usize>(1)?;
            let mut covers=db.prepare(&format!("SELECT m.album,m.payload FROM media m WHERE {calendar} AND m.year=?4 ORDER BY m.kind,m.scope,m.id LIMIT 32"))?;
            let mut rows = covers.query(params![
                query.date.month(),
                query.date.day(),
                query.date.year(),
                year
            ])?;
            while let Some(row) = rows.next()? {
                if let Some(cover) = item(row, source, current) {
                    result.memories.push((year, count, cover));
                    break;
                }
            }
        }
    }
    if let Some(MapQuery {
        camera: cam,
        viewport: rect,
        scope,
        filters,
        album_page,
    }) = query.map
    {
        let album_visibility = if query.sharing_validated {
            ""
        } else {
            "WHERE scope=0"
        };
        result.album_total = db.query_row(
            &format!("SELECT count(*) FROM album_list {album_visibility}"),
            [],
            |row| row.get(0),
        )?;
        let mut albums=db.prepare(&format!("SELECT scope,id,title FROM album_list {album_visibility} ORDER BY title COLLATE natural_name,scope,id LIMIT 8 OFFSET ?1"))?;
        result.albums = albums
            .query_map([album_page * 8], |row| {
                let scope = Space::ALL
                    .get(row.get::<_, usize>(0)?)
                    .copied()
                    .ok_or(rusqlite::Error::InvalidQuery)?;
                Ok(Album {
                    scope,
                    id: row.get(1)?,
                    title: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let scope = filters
            .album
            .or(filters.place)
            .map(|filter| filter.0)
            .or_else(|| filters.subject.map(|filter| filter.0))
            .or(scope);
        if !query.sharing_validated && scope.is_some_and(|scope| scope != Space::Personal) {
            return Ok(result);
        }
        let scope = if query.sharing_validated {
            scope
        } else {
            Some(Space::Personal)
        };
        let scope_id = scope.map_or(-1, |scope| scope as i32);
        let predicate = map_predicate(filters);
        let mut dates=db.prepare(&format!("SELECT DISTINCT m.year,m.month FROM media m WHERE m.year IS NOT NULL AND (?1<0 OR m.scope=?1) AND {} ORDER BY m.year DESC,m.month",map_predicate(MapFilters{date:MapDate::All,..filters})))?;
        result.dates = dates
            .query_map([scope_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        (result.matches.0,result.matches.1)=db.query_row(&format!("SELECT count(*),count(m.x) FROM media m WHERE (?1<0 OR m.scope=?1) AND {predicate}"),[scope_id],|row|Ok((row.get(0)?,row.get(1)?)))?;
        let mut fit=db.prepare(&format!("SELECT min(x),min(y),max(x),max(y) FROM media m WHERE m.x IS NOT NULL AND (?1<0 OR m.scope=?1) AND {predicate} GROUP BY CAST(x*4096 AS INTEGER)"))?;
        result.fit = fit
            .query_map([scope_id], |r| {
                Ok([(r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?)])
            })?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect();
        if filters.draw_route() {
            let mut line=db.prepare(&format!("SELECT m.x,m.y,m.captured FROM media m WHERE m.x IS NOT NULL AND m.captured IS NOT NULL AND (?1<0 OR m.scope=?1) AND {predicate} ORDER BY m.captured,m.scope,m.id LIMIT 12000"))?;
            let points = line.query_map([scope_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
            result.route = crate::explore::photo_route(
                points.take_while(|_| current()).filter_map(Result::ok),
            );
        }
        let cols = (cam.extent() / 67.0).ceil() as i32;
        let hx = (f64::from(rect.w) / 2.0 + 70.0) / cam.extent();
        let hy = (f64::from(rect.h) / 2.0 + 70.0) / cam.extent();
        let mut groups=db.prepare(&format!(
            "WITH visible AS (SELECT m.scope,m.album,m.id,m.kind,m.x,m.y,
             CAST(m.x*?1+0.5 AS INTEGER)%?1 AS col,CAST(m.y*?1 AS INTEGER) AS row
             FROM media m WHERE m.x IS NOT NULL AND m.y BETWEEN ?2 AND ?3
             AND (m.x BETWEEN ?4 AND ?5 OR m.x BETWEEN ?4-1 AND ?5-1 OR m.x BETWEEN ?4+1 AND ?5+1)
             AND (?6<0 OR m.scope=?6) AND {predicate}),
             rollup AS (SELECT v.*,count(*) OVER cell AS n,avg(CASE WHEN col=0 AND x>0.5 THEN x-1 ELSE x END) OVER cell AS cx,
             avg(y) OVER cell AS cy,row_number() OVER (PARTITION BY col,row ORDER BY kind,scope,id) AS rank
             FROM visible v WINDOW cell AS (PARTITION BY col,row))
             SELECT r.col,r.row,r.n,r.cx,r.cy,m.album,m.payload
             FROM rollup r JOIN media m USING(scope,id,album) WHERE r.rank=1"))?;
        let mut rows = groups.query(params![
            cols,
            cam.y - hy,
            cam.y + hy,
            cam.x - hx,
            cam.x + hx,
            scope_id
        ])?;
        while let Some(row) = rows.next()? {
            if !current() {
                break;
            }
            let album = row.get::<_, u64>(5)?;
            let Ok(mut cover) = serde_json::from_str::<Item>(&row.get::<_, String>(6)?) else {
                continue;
            };
            if cover.space == Space::Received {
                let (Some(reference), Some(share)) =
                    (cover.image.as_mut(), source.indexed_share(album, current))
                else {
                    continue;
                };
                reference.share = Some(share);
            }
            result.locations.push(Point {
                center: (row.get(3)?, row.get(4)?),
                count: row.get(2)?,
                cover,
                filter: Filter::Cell {
                    scope,
                    filters,
                    column: row.get(0)?,
                    row: row.get(1)?,
                    columns: cols,
                },
            });
        }
    }
    Ok(result)
}

pub fn remove(path: &Path) {
    let _ = fs::remove_file(path);
    for suffix in ["-wal", "-shm"] {
        let mut result = path.as_os_str().to_os_string();
        result.push(suffix);
        let _ = fs::remove_file(PathBuf::from(result));
    }
    let _ = fs::remove_file(path.with_extension("damaged"));
}

pub fn clear_cache(path: &Path) {
    if crate::sdl::TV && crate::runtime::tv_persistent_path(path) {
        if let Err(error) =
            crate::runtime::save_private(&path.with_extension("imported"), b"cache cleared\n")
        {
            crate::runtime::log(
                "cache",
                &format!(
                    "Metadata migration marker failed {}",
                    crate::runtime::error_code(&error)
                ),
            );
        }
    }
    remove(path);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        explore::{Camera, Location},
        geometry::Rect,
    };
    use chrono::Local;
    use std::{sync::atomic::AtomicBool, time::Instant};

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            remove(&self.0);
        }
    }

    #[test]
    fn account_snapshot_preserves_timeline_and_does_not_restore_after_clear() {
        let root =
            std::env::temp_dir().join(format!("uxphotos-index-migration-{}", std::process::id()));
        let before = root.join("before");
        let after = root.join("after");
        assert!(crate::runtime::private_directory(&before));
        assert!(crate::runtime::private_directory(&after));
        let old = path(&before, "https://nas.test/", "one");
        let new = path(&after, "https://nas.test/", "one");
        let other = path(&after, "https://nas.test/", "two");
        let source = Source::Demo(AtomicBool::new(false));
        let filter = Filter::Gallery {
            scope: Space::Personal,
            album: 0,
            videos: false,
        };
        let cold = Instant::now();
        let mut db = open_write(&old).unwrap();
        let cold_ms = cold.elapsed().as_secs_f64() * 1000.0;
        let fixture = source
            .discovery_page(Space::Personal, Collection::Timeline, 0, &|| true)
            .unwrap();
        let update = db.transaction().unwrap();
        write_batch(&update, Space::Personal, 0, 1, &fixture.items).unwrap();
        update
            .execute("INSERT INTO scan VALUES (0,0,0,1,1,?1)", [time()])
            .unwrap();
        update.commit().unwrap();
        let cold_years = gallery_years(&old, filter, SortOrder::Newest).unwrap();
        assert!(cold_years.complete && !cold_years.starts.is_empty());
        assert!(recover_index(&new, &old, &|| true).unwrap());
        let warm = Instant::now();
        let warm_years = gallery_years(&new, filter, SortOrder::Newest).unwrap();
        let warm_ms = warm.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(cold_years.starts, warm_years.starts);
        assert!(warm_years.complete && !other.exists());
        let mut migrated = open_write(&new).unwrap();
        scan_lane(
            &mut migrated,
            &source,
            Space::Personal,
            0,
            false,
            &|| true,
            &|| panic!("warm scan requested a page"),
        )
        .unwrap();
        eprintln!("synthetic metadata cold SQLite setup={cold_ms:.2}ms warm year query={warm_ms:.2}ms with no rescan");
        drop(migrated);
        drop(db);
        remove(&new);
        assert!(!recover_index(&new, &old, &|| true).unwrap());
        assert!(old.is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn year_seek_uses_scoped_metadata_without_loading_preceding_gallery_pages() {
        let disk = Scratch(std::env::temp_dir().join(format!(
            "uxphotos-year-seek-{}-{}.sqlite3", std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        )));
        let source = Source::Demo(AtomicBool::new(false));
        let template = source
            .discovery_page(Space::Personal, Collection::Timeline, 0, &|| true)
            .unwrap()
            .items
            .remove(0);
        let mut db = open_write(&disk.0).unwrap();
        let gallery = Filter::Gallery {
            scope: Space::Personal,
            album: 0,
            videos: false,
        };
        let commit = db.transaction().unwrap();
        for year in (2002..=2026).filter(|year| *year != 2014) {
            let stamp = NaiveDate::from_ymd_opt(year, 7, 1)
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap()
                .and_utc()
                .timestamp();
            let samples: Vec<_> = (0..1300)
                .map(|id| {
                    let mut item = template.clone();
                    item.id = year as u64 * 2000 + id;
                    item.kind = if id % 2 == 0 {
                        crate::model::Kind::Photo
                    } else {
                        crate::model::Kind::Video
                    };
                    item.time = Some(stamp);
                    item.captured = (id != 0).then_some(stamp);
                    item
                })
                .collect();
            write_batch(&commit, Space::Personal, 0, 1, &samples).unwrap();
            write_batch(&commit, Space::Personal, 3, 1, &samples[..2]).unwrap();
        }
        commit.commit().unwrap();
        assert!(
            !gallery_years(&disk.0, gallery, SortOrder::Newest)
                .unwrap()
                .complete
        );
        db.execute_batch("INSERT INTO scan VALUES (0,0,0,1,1,0),(0,3,0,1,1,0);")
            .unwrap();
        let start = Instant::now();
        let new = gallery_years(&disk.0, gallery, SortOrder::Newest).unwrap();
        assert!(new.complete);
        assert_eq!(new.starts.len(), 24);
        assert_eq!(new.starts.first(), Some(&(2026, 0)));
        assert_eq!(new.starts.last(), Some(&(2002, 29900)));
        assert!(!new.starts.iter().any(|&(year, _)| year == 2014));
        let old_page = page(&disk.0, &source, gallery, SortOrder::Newest, 29900, &|| {
            true
        })
        .unwrap();
        assert_eq!(old_page.items.len(), 72);
        assert!(old_page
            .items
            .iter()
            .all(|item| item.time.and_then(local_day).unwrap().year() == 2002));
        let old = gallery_years(&disk.0, gallery, SortOrder::Oldest).unwrap();
        assert_eq!(old.starts.last(), Some(&(2026, 29900)));
        assert_eq!(
            page(&disk.0, &source, gallery, SortOrder::Oldest, 29900, &|| {
                true
            })
            .unwrap()
            .items[0]
                .time
                .and_then(local_day)
                .unwrap()
                .year(),
            2026
        );
        let navigation_started = Instant::now();
        for (sort, plan, before, after) in [
            (SortOrder::Newest, &new, 2025, 2023),
            (SortOrder::Oldest, &old, 2023, 2025),
        ] {
            let anchor = plan
                .starts
                .iter()
                .find(|&&(year, _)| year == 2024)
                .unwrap()
                .1;
            let earlier = page_slice(
                &disk.0,
                &source,
                gallery,
                sort,
                anchor - PAGE..anchor,
                &|| true,
            )
            .unwrap();
            let first = page(&disk.0, &source, gallery, sort, anchor, &|| true).unwrap();
            let next_year = page(&disk.0, &source, gallery, sort, anchor + 1300, &|| true).unwrap();
            let year = |item: &Item| item.time.and_then(local_day).unwrap().year();
            assert!(earlier.items.iter().all(|item| year(item) == before));
            assert!(first.items.iter().all(|item| year(item) == 2024));
            assert!(next_year.items.iter().all(|item| year(item) == after));
            assert_ne!(earlier.items.last().unwrap().id, first.items[0].id);
            assert_eq!(earlier.next, Some(anchor));
        }
        eprintln!(
            "Indexed 2024 and both neighboring years in both sort directions: {:.1} ms, zero network requests",
            navigation_started.elapsed().as_secs_f64()*1000.0
        );
        let videos = Filter::Gallery {
            scope: Space::Personal,
            album: 0,
            videos: true,
        };
        assert_eq!(
            gallery_years(&disk.0, videos, SortOrder::Oldest)
                .unwrap()
                .starts[1],
            (2003, 650)
        );
        let album = Filter::Gallery {
            scope: Space::Personal,
            album: 3,
            videos: false,
        };
        assert_eq!(
            gallery_years(&disk.0, album, SortOrder::Newest)
                .unwrap()
                .starts[1],
            (2025, 2)
        );
        let shared = Filter::Gallery {
            scope: Space::Shared,
            album: 0,
            videos: false,
        };
        assert!(gallery_years(&disk.0, shared, SortOrder::Newest)
            .unwrap()
            .starts
            .is_empty());
        assert!(
            page(&disk.0, &source, gallery, SortOrder::Newest, 0, &|| false)
                .unwrap()
                .items
                .is_empty()
        );
        eprintln!("31,200-library year index and two distant pages {:.1} ms, {} bytes, zero network requests",
            start.elapsed().as_secs_f64()*1000.0, fs::metadata(&disk.0).unwrap().len());
    }

    #[test]
    fn grouped_places_count_distinct_photos_across_pages_and_scopes() {
        let scratch = Scratch(std::env::temp_dir().join(format!(
            "uxphotos-city-groups-{}-{}.sqlite3",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        )));
        let mut db = open_write(&scratch.0).unwrap();
        let source = Source::Demo(AtomicBool::new(false));
        let template = source
            .discovery_page(Space::Personal, Collection::Timeline, 0, &|| true)
            .unwrap()
            .items
            .remove(0);
        let photo = |id, label: &str, city: &str, country: &str| {
            let mut item = template.clone();
            item.id = id;
            let mut geo = Location::new(46.3, 14.11, Some(label.into())).unwrap();
            geo.city = Some(city.into());
            geo.country = Some(country.into());
            item.geo = Some(geo);
            item
        };
        let mut personal = vec![
            photo(1, "City Center", "Bled", "Slovenia"),
            photo(1, "City Center", "Bled", "Slovenia"),
            photo(2, "Lakeside", "Bled", "Slovenia"),
            photo(3, "Bled, Austria", "Bled", "Austria"),
        ];
        personal.extend((0..=PAGE).map(|i| {
            let city = format!("City {i}");
            photo(100 + i as u64, &city, &city, "Slovenia")
        }));
        let mut unnamed = template;
        unnamed.id = 4;
        unnamed.geo = Location::new(45.1, 13.9, None);
        personal.push(unnamed);
        let tx = db.transaction().unwrap();
        write_batch(&tx, Space::Personal, 0, 1, &personal).unwrap();
        write_batch(&tx, Space::Personal, 17, 1, &personal[..1]).unwrap();
        write_batch(&tx, Space::Shared, 0, 1, &personal[..1]).unwrap();
        tx.commit().unwrap();

        use PlaceGrouping::{Cities, Countries, Detailed};
        let groups = |scope, grouping, offset| {
            places(&scratch.0, scope, grouping, offset, &|| true).unwrap()
        };
        let first = groups(Space::Personal, Cities, 0);
        assert_eq!(first.next, Some(PAGE));
        assert_eq!(first.items[0].title, "Bled, Slovenia");
        assert_eq!(first.items[0].count, Some(2));
        let second = groups(Space::Personal, Cities, PAGE);
        assert_eq!(second.total, Some(PAGE + 4));
        let combined = first.items.iter().chain(&second.items);
        assert_eq!(
            combined
                .clone()
                .map(|item| item.id)
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            PAGE + 4
        );
        assert!(combined.clone().any(|item| item.title == "Bled, Austria"));
        assert!(combined.clone().any(|item| item.title.contains('°')));
        assert_eq!(groups(Space::Shared, Cities, 0).items[0].count, Some(1));
        assert_eq!(
            groups(Space::Personal, Countries, 0).items[0].count,
            Some(PAGE as u64 + 3)
        );
        assert_eq!(
            groups(Space::Personal, Detailed, PAGE).total,
            Some(PAGE + 5)
        );
        let members = page(
            &scratch.0,
            &source,
            Filter::Place {
                scope: Space::Personal,
                id: first.items[0].id,
            },
            SortOrder::Newest,
            0,
            &|| true,
        )
        .unwrap();
        assert_eq!(members.items.len(), 2);
        assert!(members.items.iter().all(|item| [1, 2].contains(&item.id)));
    }

    #[test]
    fn markers_keep_album_and_calendar_constraints_and_validate_shared_access() {
        let scratch = Scratch(std::env::temp_dir().join(format!(
                "uxphotos-map-{}-{}.sqlite3",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )));
        let mut db = open_write(&scratch.0).unwrap();
        let source = Source::Demo(AtomicBool::new(false));
        let photo = source
            .discovery_page(Space::Personal, Collection::Timeline, 0, &|| true)
            .unwrap()
            .items
            .remove(0);
        let date = |year, month, day| NaiveDate::from_ymd_opt(year, month, day).unwrap();
        let fix = |id, space, date: NaiveDate, lon| {
            let mut item = photo.clone();
            item.id = id;
            item.space = space;
            item.captured = Some(
                date.and_hms_opt(12, 0, 0)
                    .unwrap()
                    .and_local_timezone(Local)
                    .single()
                    .unwrap()
                    .timestamp(),
            );
            item.geo = Location::new(46.3, lon, Some("Bled".into()));
            item
        };
        let tx = db.transaction().unwrap();
        let matching = fix(1, Space::Personal, date(2024, 5, 4), 14.11);
        write_batch(&tx, Space::Personal, 0, 1, std::slice::from_ref(&matching)).unwrap();
        let bled = matching.geo.as_ref().unwrap().place_key();
        let mut gps_only = fix(6, Space::Personal, date(2024, 5, 4), 14.11);
        gps_only.geo.as_mut().unwrap().label = None;
        write_batch(&tx, Space::Personal, 0, 1, &[gps_only]).unwrap();
        write_batch(
            &tx,
            Space::Personal,
            7,
            1,
            &[
                matching,
                fix(2, Space::Personal, date(2024, 5, 25), 14.16),
                fix(3, Space::Personal, date(2024, 6, 6), 14.22),
                fix(4, Space::Personal, date(2023, 5, 4), 14.28),
            ],
        )
        .unwrap();
        write_batch(
            &tx,
            Space::Shared,
            7,
            1,
            &[fix(5, Space::Shared, date(2024, 5, 4), 14.32)],
        )
        .unwrap();
        tx.execute_batch("INSERT INTO album_list VALUES(0,7,'Holiday'),(1,7,'Shared holiday');")
            .unwrap();
        tx.commit().unwrap();
        let camera = Camera::fit_points(vec![(0.539, 0.355)], Rect::FULL).unwrap();
        let groups = places(
            &scratch.0,
            Space::Personal,
            PlaceGrouping::Detailed,
            0,
            &|| true,
        )
        .unwrap();
        assert_eq!(groups.total, Some(2));
        let bled_card = groups.items.iter().find(|item| item.id == bled).unwrap();
        assert_eq!(bled_card.title, "Bled");
        assert_eq!(bled_card.count, Some(1));
        assert!(groups.items.iter().any(|item| item.title.contains('°')));
        assert!(places(
            &scratch.0,
            Space::Shared,
            PlaceGrouping::Detailed,
            0,
            &|| true
        )
        .unwrap()
        .items
        .is_empty());
        let members = page(
            &scratch.0,
            &source,
            Filter::Place {
                scope: Space::Personal,
                id: bled,
            },
            SortOrder::Newest,
            0,
            &|| true,
        )
        .unwrap();
        assert_eq!(
            members.items.iter().map(|item| item.id).collect::<Vec<_>>(),
            [1]
        );
        for (date_filter, count) in [
            (MapDate::All, 4),
            (MapDate::Year(2024), 3),
            (MapDate::Month(2024, 5), 2),
            (MapDate::Range(date(2024, 5, 1), date(2024, 5, 10)), 1),
        ] {
            let filters = MapFilters {
                place: None,
                subject: None,
                album: Some((Space::Personal, 7)),
                date: date_filter,
                route: false,
            };
            let map = MapQuery {
                camera,
                viewport: Rect::FULL,
                scope: None,
                filters,
                album_page: 0,
            };
            let query = Query {
                date: date(2026, 1, 1),
                shared: false,
                videos: true,
                memories: false,
                sharing_validated: false,
                map: Some(map),
            };
            let summary = summary(&scratch.0, &source, query, &|| true).unwrap();
            assert_eq!(summary.matches, (count, count));
            assert_eq!(summary.album_total, 1);
            assert!(!summary.fit.is_empty());
            if count == 1 {
                let selected = &summary.locations[0];
                let items = page(
                    &scratch.0,
                    &source,
                    selected.filter,
                    SortOrder::Oldest,
                    0,
                    &|| true,
                )
                .unwrap()
                .items;
                assert_eq!(items.iter().map(|item| item.id).collect::<Vec<_>>(), [1]);
            }
        }
        let map = MapQuery {
            camera,
            viewport: Rect::FULL,
            scope: None,
            filters: MapFilters {
                album: Some((Space::Shared, 7)),
                ..MapFilters::default()
            },
            album_page: 0,
        };
        let query = Query {
            date: date(2026, 1, 1),
            shared: false,
            videos: true,
            memories: false,
            sharing_validated: false,
            map: Some(map),
        };
        assert_eq!(
            summary(&scratch.0, &source, query, &|| true)
                .unwrap()
                .matches,
            (0, 0)
        );
        assert_eq!(
            summary(
                &scratch.0,
                &source,
                Query {
                    sharing_validated: true,
                    ..query
                },
                &|| true
            )
            .unwrap()
            .matches,
            (1, 1)
        );
    }

    #[test]
    fn bounded_100000_item_index_resumes_queries_and_pages() {
        let scratch = Scratch(std::env::temp_dir().join(format!(
                "uxphotos-index-{}-{}.sqlite3",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )));
        let path = &scratch.0;
        let mut db = open_write(path).unwrap();
        let source = Source::Demo(AtomicBool::new(false));
        let item = source
            .discovery_page(Space::Personal, Collection::Timeline, 0, &|| true)
            .unwrap()
            .items
            .remove(0);
        let date = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let capture = NaiveDate::from_ymd_opt(2021, 12, 1)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_local_timezone(Local)
            .single()
            .unwrap()
            .timestamp();
        let start = Instant::now();
        for offset in (0..100_000).step_by(PAGE) {
            let end = (offset + PAGE).min(100_000);
            let items = (offset..end)
                .map(|id| {
                    let mut row = item.clone();
                    row.id = id as u64 + 1;
                    row.title = format!("Photo {}.jpg", row.id);
                    row.captured = Some(if id % 3 == 0 {
                        capture
                    } else {
                        capture - 86400
                    });
                    row.geo = Location::new(
                        46.37 + (id % 257) as f64 / 5000.0,
                        14.11 + (id % 319) as f64 / 5000.0,
                        None,
                    );
                    row
                })
                .collect::<Vec<_>>();
            let tx = db.transaction().unwrap();
            write_batch(&tx, Space::Personal, 0, 1, &items).unwrap();
            tx.execute("INSERT OR REPLACE INTO scan VALUES(0,0,?1,1,0,0)", [end])
                .unwrap();
            tx.commit().unwrap();
            if offset < 10_000 && end >= 10_000 {
                eprintln!(
                    "Index 10,008 inserts {:.1} ms",
                    start.elapsed().as_secs_f64() * 1000.0
                );
                drop(db);
                db = open_write(path).unwrap();
                assert_eq!(
                    db.query_row("SELECT cursor FROM scan WHERE scope=0", [], |row| row
                        .get::<_, usize>(0))
                        .unwrap(),
                    end
                );
            }
        }
        eprintln!(
            "Index 100,000 inserts {:.1} ms",
            start.elapsed().as_secs_f64() * 1000.0
        );
        let position = Location::new(46.39, 14.13, None).unwrap().project();
        let camera = Camera {
            x: position.0,
            y: position.1,
            zoom: 8,
        };
        let query = Query {
            date,
            shared: false,
            videos: true,
            memories: true,
            sharing_validated: false,
            map: Some(MapQuery {
                camera,
                viewport: Rect::new(0.0, 0.0, 1150.0, 824.0),
                scope: None,
                filters: MapFilters::default(),
                album_page: 0,
            }),
        };
        let start = Instant::now();
        let result = summary(path, &source, query, &|| true).unwrap();
        let elapsed = start.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(result.total, 100_000);
        assert_eq!(result.geographic, 100_000);
        assert_eq!(result.memories[0].0, 2021);
        assert_eq!(result.memories[0].1, 33_334);
        assert_eq!(
            result
                .locations
                .iter()
                .map(|point| point.count)
                .sum::<usize>(),
            100_000
        );
        let filter = Filter::Calendar {
            year: 2021,
            month: 12,
            day: 1,
            shared: false,
            videos: true,
        };
        let start = Instant::now();
        let final_page = page(path, &source, filter, SortOrder::NameAsc, 33_300, &|| true).unwrap();
        assert_eq!(final_page.items.len(), 34);
        assert_eq!(final_page.items.last().unwrap().id, 100_000);
        assert!(final_page.next.is_none());
        eprintln!("Index query map and Memories {elapsed:.1} ms, final natural-sort page {:.1} ms, SQLite {} bytes",
            start.elapsed().as_secs_f64()*1000.0,result.size);
    }
}
