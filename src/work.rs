use crate::{
    auth::AccountClient,
    demo,
    model::{Collection, ImageKey, Quality, SortOrder, Space},
    session::Ticket,
    synology::{Client, Error, Page},
};
use image::{ImageDecoder, ImageReader, Limits, RgbaImage};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub enum Source {
    Demo(AtomicBool),
    Nas(Box<AccountClient>),
}

impl Source {
    pub fn indexed_share(
        &self,
        album: u64,
        current: &dyn Fn() -> bool,
    ) -> Option<Arc<crate::model::Share>> {
        let Self::Nas(client) = self else {
            return None;
        };
        client
            .request(current, |client| {
                client.indexed_share(album).ok_or(Error::Permission)
            })
            .ok()
    }
    fn page(
        &self,
        space: Space,
        collection: Collection,
        offset: usize,
        sort: SortOrder,
        retry_scope: bool,
        current: &dyn Fn() -> bool,
    ) -> Result<Page, Error> {
        if matches!(
            collection,
            Collection::OwnAlbums | Collection::ReceivedAlbums
        ) {
            let scope = if collection == Collection::ReceivedAlbums {
                Space::Received
            } else {
                space
            };
            return self.album_page(scope, offset, sort, retry_scope, current);
        }
        if collection == Collection::Albums && space == Space::Personal {
            // The two authorized catalogs have independent cursors. Reserve the top
            // half-word value for a finished lane. This encoding fits ARMv7 usize.
            const DONE: usize = u16::MAX as usize;
            let mut lanes = [Vec::new(), Vec::new()];
            let mut next = 0;
            let mut total = Some(0usize);
            for (shift, scope) in [(0, Space::Personal), (16, Space::Received)] {
                let cursor = (offset >> shift) & DONE;
                let mut continuation = DONE;
                if cursor != DONE {
                    if let Some(page) =
                        self.album_lane(scope, cursor, sort, retry_scope, current)?
                    {
                        lanes[shift / 16] = page.items;
                        continuation = page.next.unwrap_or(DONE).min(DONE);
                        total = total.zip(page.total).map(|(a, b)| a.saturating_add(b));
                    }
                } else {
                    total = None;
                }
                next |= continuation << shift;
            }
            let [personal, received] = lanes;
            let mut received = received.into_iter();
            let mut items = Vec::with_capacity(personal.len() + received.len());
            for personal in personal {
                items.push(personal);
                items.extend(received.next());
            }
            items.extend(received);
            return Ok(Page {
                items,
                next: (next != u32::MAX as usize).then_some(next),
                total,
            });
        }
        self.single_page(space, collection, offset, sort, retry_scope, current)
    }

    fn album_lane(
        &self,
        space: Space,
        cursor: usize,
        sort: SortOrder,
        retry: bool,
        current: &dyn Fn() -> bool,
    ) -> Result<Option<Page>, Error> {
        match self.album_page(space, cursor, sort, retry, current) {
            Ok(page) => Ok(Some(page)),
            Err(Error::Unsupported | Error::Permission | Error::Dsm(602)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn album_page(
        &self,
        space: Space,
        offset: usize,
        sort: SortOrder,
        retry: bool,
        current: &dyn Fn() -> bool,
    ) -> Result<Page, Error> {
        self.single_page(space, Collection::Albums, offset, sort, retry, current)
    }

    pub fn discovery_page(
        &self,
        space: Space,
        collection: Collection,
        offset: usize,
        current: &dyn Fn() -> bool,
    ) -> Result<Page, Error> {
        match self {
            Self::Demo(faults) => Ok(demo::page(space, collection, offset, faults)),
            Self::Nas(client) => client.request(current, |client| {
                if !client.has_space(space) {
                    return Err(Error::Unsupported);
                }
                client.discovery_page(space, collection, offset, current)
            }),
        }
    }
    fn single_page(
        &self,
        space: Space,
        collection: Collection,
        offset: usize,
        sort: SortOrder,
        retry_scope: bool,
        current: &dyn Fn() -> bool,
    ) -> Result<Page, Error> {
        match self {
            Self::Demo(faults) => {
                if faults.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(350));
                    if offset == 144 {
                        return Err(Error::Network);
                    }
                }
                Ok(demo::page(space, collection, offset, faults))
            }
            Self::Nas(client) => client.request(current, |client| {
                if retry_scope {
                    client.clear_scope_failure();
                }
                client.page_ordered(space, collection, offset, sort, current)
            }),
        }
    }

    fn ordered_page(&self, query: PageQuery, current: &dyn Fn() -> bool) -> Result<Page, Error> {
        let PageQuery {
            space,
            collection,
            offset,
            sort,
            retry_scope,
        } = query;
        let albums = matches!(
            collection,
            Collection::Albums | Collection::OwnAlbums | Collection::ReceivedAlbums
        );
        if !sort.by_date() || (albums || matches!(self, Self::Demo(_))) && sort == SortOrder::Oldest
        {
            return sorted_snapshot(
                |offset| {
                    self.page(
                        space,
                        collection,
                        offset,
                        SortOrder::Newest,
                        retry_scope && offset == 0,
                        current,
                    )
                },
                sort,
                current,
            );
        }
        self.page(space, collection, offset, sort, retry_scope, current)
    }

    fn location_page(
        &self,
        query: PageQuery,
        index: Option<&std::path::Path>,
        grouping: crate::explore::PlaceGrouping,
        current: &dyn Fn() -> bool,
    ) -> Result<Page, Error> {
        let PageQuery {
            space,
            collection,
            offset,
            sort,
            retry_scope,
        } = query;
        if matches!(self, Self::Demo(_)) {
            let photos = crate::explore::demo_at(chrono::Local::now().date_naive(), space);
            let items = match collection {
                Collection::Places => {
                    let mut groups = std::collections::BTreeMap::new();
                    for photo in photos {
                        let Some(geo) = &photo.geo else {
                            continue;
                        };
                        let key = geo.group_key(grouping);
                        let title = geo.group_title(grouping);
                        let place = groups.entry(key).or_insert_with(|| crate::model::Item {
                            id: key,
                            kind: crate::model::Kind::Place,
                            title,
                            count: Some(0),
                            ..photo
                        });
                        place.count = place.count.map(|count| count + 1);
                    }
                    let mut places: Vec<_> = groups.into_values().collect();
                    places
                        .sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.title.cmp(&b.title)));
                    places
                }
                Collection::Place(id) => sort.arrange(
                    photos
                        .into_iter()
                        .filter(|photo| {
                            photo.geo.as_ref().is_some_and(|geo| {
                                geo.group_key(crate::explore::PlaceGrouping::from_key(id)) == id
                            })
                        })
                        .collect(),
                ),
                _ => unreachable!(),
            };
            let total = items.len();
            return Ok(Page {
                items: items.into_iter().skip(offset).take(72).collect(),
                next: (offset + 72 < total).then_some(offset + 72),
                total: Some(total),
            });
        }
        if space == Space::Shared && offset == 0 && collection == Collection::Places {
            self.page(
                space,
                Collection::Timeline,
                0,
                SortOrder::Newest,
                retry_scope,
                current,
            )?;
        }
        let Some(path) = index.filter(|path| path.is_file()) else {
            return Ok(Page {
                items: Vec::new(),
                next: None,
                total: None,
            });
        };
        match collection {
            Collection::Places => {
                crate::library_index::places(path, space, grouping, offset, current)
            }
            Collection::Place(id) => crate::library_index::page(
                path,
                self,
                crate::library_index::Filter::Place { scope: space, id },
                sort,
                offset,
                current,
            ),
            _ => unreachable!(),
        }
    }

    fn image(&self, key: &ImageKey, current: &dyn Fn() -> bool) -> Result<Vec<u8>, Error> {
        match self {
            Self::Demo(_) => key
                .0
                .demo
                .and_then(demo::image_bytes)
                .map(|bytes| bytes.to_vec())
                .ok_or(Error::Image),
            Self::Nas(client) => client.request(current, |client| {
                if key.1 == Quality::Full {
                    client.full_image(key, current)
                } else {
                    client.image(key, current)
                }
            }),
        }
    }
}

const SORT_LIMIT: usize = 12_000;

#[cfg(test)]
#[test]
fn filename_snapshot_sorts_all_four_received_album_pages() {
    let mut offsets = Vec::new();
    let fixture = demo::page(
        Space::Received,
        Collection::Album(1),
        0,
        &AtomicBool::new(false),
    )
    .items
    .remove(0);
    for sort in [SortOrder::NameAsc, SortOrder::NameDesc] {
        offsets.clear();
        let result = sorted_snapshot(
            |offset| {
                offsets.push(offset);
                let end = (offset + 72).min(259);
                let items = (offset..end)
                    .map(|row| {
                        let serial = (row * 73) % 259 + 1;
                        let mut item = fixture.clone();
                        item.id = serial as u64;
                        item.title =
                            format!("{}12-v2-{serial}.JPG", if row % 2 == 0 { "Č" } else { "č" });
                        item
                    })
                    .collect();
                Ok(Page {
                    items,
                    next: (end < 259).then_some(end),
                    total: Some(259),
                })
            },
            sort,
            &|| true,
        )
        .unwrap();
        assert_eq!(offsets, [0, 72, 144, 216]);
        assert_eq!(result.total, Some(259));
        let mut expected = (1..=259).collect::<Vec<_>>();
        if sort == SortOrder::NameDesc {
            expected.reverse();
        }
        assert_eq!(
            result.items.iter().map(|item| item.id).collect::<Vec<_>>(),
            expected
        );
    }
    let too_large = sorted_snapshot(
        |_| {
            Ok(Page {
                items: Vec::new(),
                total: Some(SORT_LIMIT + 1),
                next: None,
            })
        },
        SortOrder::NameAsc,
        &|| true,
    );
    assert_eq!(too_large.unwrap_err(), Error::SortLimit);
    assert_eq!(
        sorted_snapshot(
            |_| panic!("cancelled sort fetched metadata"),
            SortOrder::NameAsc,
            &|| false
        )
        .unwrap_err(),
        Error::Cancelled
    );
}

fn sorted_snapshot(
    mut load: impl FnMut(usize) -> Result<Page, Error>,
    sort: SortOrder,
    current: &dyn Fn() -> bool,
) -> Result<Page, Error> {
    let mut items = Vec::new();
    let mut identities = HashSet::new();
    let mut cursor = 0;
    let mut scanned = 0usize;
    loop {
        if !current() {
            return Err(Error::Cancelled);
        }
        let page = load(cursor)?;
        if page.total.is_some_and(|total| total > SORT_LIMIT) {
            return Err(Error::SortLimit);
        }
        scanned = scanned.saturating_add(page.items.len().max(1));
        for item in page.items {
            if identities.insert((item.space, item.kind, item.id)) {
                items.push(item);
            }
        }
        if scanned > SORT_LIMIT {
            return Err(Error::SortLimit);
        }
        match page.next {
            Some(next) if next <= cursor => return Err(Error::Invalid),
            Some(next) => cursor = next,
            None if page.total.is_some_and(|total| total > scanned) => return Err(Error::Invalid),
            None => break,
        }
    }
    let items = sort.arrange(items);
    Ok(Page {
        total: Some(items.len()),
        items,
        next: None,
    })
}

pub struct PageQuery {
    pub space: Space,
    pub collection: Collection,
    pub offset: usize,
    pub sort: SortOrder,
    pub retry_scope: bool,
}

// DSM can paginate before applying the media-type filter and can substitute
// indexing dates. Cache a local capture-date catalog for both sort directions.
struct VideoCatalog {
    source: std::sync::Weak<Source>,
    space: Space,
    loaded: Instant,
    db: rusqlite::Connection,
}

impl VideoCatalog {
    fn scan(
        source: &Arc<Source>,
        space: Space,
        mut load: impl FnMut(usize) -> Result<Page, Error>,
        current: &dyn Fn() -> bool,
    ) -> Result<Self, Error> {
        let invalid = |_| Error::Invalid;
        // An empty SQLite path creates a private temporary database.
        let mut db = rusqlite::Connection::open("").map_err(invalid)?;
        db.execute_batch(
            "PRAGMA cache_size=-2048; PRAGMA temp_store=FILE;
            CREATE TABLE videos(id INTEGER PRIMARY KEY, taken INTEGER, name TEXT, payload TEXT);",
        )
        .map_err(invalid)?;
        let tx = db.transaction().map_err(invalid)?;
        let mut cursor = 0;
        loop {
            if !current() {
                return Err(Error::Cancelled);
            }
            let page = load(cursor)?;
            let mut add = tx
                .prepare_cached("INSERT OR REPLACE INTO videos VALUES (?1,?2,?3,?4)")
                .map_err(invalid)?;
            for item in page
                .items
                .into_iter()
                .filter(|item| item.kind == crate::model::Kind::Video)
            {
                let payload = serde_json::to_string(&item).map_err(|_| Error::Invalid)?;
                add.execute(rusqlite::params![
                    item.id,
                    item.captured,
                    item.title.to_lowercase(),
                    payload
                ])
                .map_err(invalid)?;
            }
            match page.next {
                Some(next) if next > cursor => cursor = next,
                Some(_) => return Err(Error::Invalid),
                None => break,
            }
        }
        tx.commit().map_err(invalid)?;
        db.create_collation("natural_name", |a, b| {
            crate::model::natural_cmp(a.as_bytes(), b.as_bytes())
        })
        .map_err(invalid)?;
        db.execute_batch(
            "CREATE INDEX video_newest ON videos(taken IS NULL, taken DESC, id);
                          CREATE INDEX video_oldest ON videos(taken IS NULL, taken ASC, id);",
        )
        .map_err(invalid)?;
        Ok(Self {
            source: Arc::downgrade(source),
            space,
            loaded: Instant::now(),
            db,
        })
    }

    fn page(&self, sort: SortOrder, offset: usize) -> Result<Page, Error> {
        let order = match sort {
            SortOrder::Newest => "taken IS NULL,taken DESC,id",
            SortOrder::Oldest => "taken IS NULL,taken ASC,id",
            SortOrder::NameAsc => "name COLLATE natural_name ASC,id",
            SortOrder::NameDesc => "name COLLATE natural_name DESC,id",
        };
        let total: usize = self
            .db
            .query_row("SELECT COUNT(*) FROM videos", [], |row| row.get(0))
            .map_err(|_| Error::Invalid)?;
        let mut select = self
            .db
            .prepare(&format!(
                "SELECT payload FROM videos ORDER BY {order} LIMIT ?1 OFFSET ?2"
            ))
            .map_err(|_| Error::Invalid)?;
        let mut rows = select
            .query(rusqlite::params![crate::synology::PAGE_SIZE, offset])
            .map_err(|_| Error::Invalid)?;
        let mut items = Vec::new();
        while let Some(row) = rows.next().map_err(|_| Error::Invalid)? {
            let payload: String = row.get(0).map_err(|_| Error::Invalid)?;
            items.push(serde_json::from_str(&payload).map_err(|_| Error::Invalid)?);
        }
        let end = offset + items.len();
        Ok(Page {
            items,
            total: Some(total),
            next: (end < total).then_some(end),
        })
    }
}

#[test]
fn video_catalog_sorts_capture_dates_across_pages_and_keeps_unknown_last() {
    let source = Arc::new(Source::Demo(AtomicBool::new(false)));
    let filter = |offset| {
        let mut page = demo::page(
            Space::Personal,
            Collection::Videos,
            offset,
            &AtomicBool::new(false),
        );
        if offset == 72 {
            page.items[0].captured = Some(2_000_000_000);
            page.items[1].captured = Some(2_000_000_000);
        }
        Ok(page)
    };
    let catalog = VideoCatalog::scan(&source, Space::Personal, filter, &|| true).unwrap();
    let first = catalog.page(SortOrder::Newest, 0).unwrap();
    assert_eq!(first.total, Some(160));
    assert_eq!(first.next, Some(72));
    assert_eq!((first.items[0].id, first.items[1].id), (802, 813));
    let oldest = catalog.page(SortOrder::Oldest, 0).unwrap();
    assert!(oldest.items[0].captured < first.items[0].captured);
    for sort in [SortOrder::Newest, SortOrder::Oldest] {
        let end = catalog.page(sort, 144).unwrap();
        assert_eq!(
            end.items
                .iter()
                .filter(|item| item.captured.is_none())
                .count(),
            5
        );
        assert!(end.items[end.items.len() - 5..]
            .iter()
            .all(|item| item.captured.is_none()));
    }
}

pub enum Request {
    Test(String),
    InspectCertificate(String),
    Login {
        server: String,
        user: String,
        password: Zeroizing<String>,
        otp: Zeroizing<String>,
        trust: bool,
        ticket: Option<Ticket>,
    },
    Phone {
        server: String,
        user: String,
        password: Zeroizing<String>,
        otp: Zeroizing<String>,
        trust: bool,
        ticket: Option<Ticket>,
    },
    Resume {
        server: String,
        user: String,
        ticket: Ticket,
        trust_device: bool,
        otp: Zeroizing<String>,
    },
    Page {
        source: Arc<Source>,
        query: PageQuery,
        index: Option<std::path::PathBuf>,
        grouping: crate::explore::PlaceGrouping,
    },
    Indexed {
        path: std::path::PathBuf,
        source: Arc<Source>,
        filter: crate::library_index::Filter,
        sort: SortOrder,
        offset: usize,
        before: Option<usize>,
    },
    GalleryYears {
        path: std::path::PathBuf,
        filter: crate::library_index::Filter,
        sort: SortOrder,
    },
    Health(Option<Arc<Source>>, String),
    LocalCheck(String),
    Logout(Arc<Source>),
}

pub enum Reply {
    Test(Result<(), Error>),
    Certificate(String, Result<crate::nas_tls::Certificate, Error>),
    Login(Result<Account, Error>),
    Phone(Result<PhoneAccount, Error>),
    Page(Result<Page, Error>),
    GalleryYears(
        crate::library_index::Filter,
        SortOrder,
        Result<crate::library_index::Years, Error>,
    ),
    Health(Result<(), Error>),
    LocalCheck(String, Result<(), Error>),
}

pub struct Account {
    pub source: Arc<Source>,
    pub first_pages: [Option<Result<Page, Error>>; 3],
    pub remembered: Option<(Ticket, Zeroizing<String>)>,
}
pub struct PhoneAccount {
    pub account: Account,
    pub remembered: Option<(Ticket, Zeroizing<String>)>,
}

pub struct ImageReply {
    pub generation: u64,
    pub key: ImageKey,
    pub result: Result<RgbaImage, Error>,
    pub decode_ms: f64,
}

struct ImageJob {
    generation: u64,
    key: ImageKey,
    source: Arc<Source>,
    limit: u32,
    gpu: Option<(u32, usize)>,
    queued_at: Instant,
    cache: Option<Arc<crate::thumbnail_cache::Cache>>,
}

#[derive(Default)]
struct ImageIo {
    disk: AtomicU64,
    nas: AtomicU64,
}

#[derive(Default)]
struct ImageQueue {
    pending: VecDeque<ImageJob>,
    active: HashSet<(u64, ImageKey)>,
    wanted: HashSet<ImageKey>,
    closed: bool,
}

pub struct Work {
    request: mpsc::SyncSender<(u64, Request)>,
    pub reply: mpsc::Receiver<(u64, Reply)>,
    queue: Arc<(Mutex<ImageQueue>, Condvar)>,
    pub images: mpsc::Receiver<ImageReply>,
    pub generation: Arc<AtomicU64>,
    session: Arc<AtomicU64>,
    pub failed: HashMap<ImageKey, (Error, Instant)>,
    pub cache_hits: u64,
    pub cache_requests: u64,
    image_io: Arc<ImageIo>,
    thumbnails: Option<Arc<crate::thumbnail_cache::Cache>>,
}

fn open_account(
    client: AccountClient,
    current: &dyn Fn() -> bool,
    fresh: bool,
) -> Result<Account, Error> {
    let page = client.request(current, |client| {
        if !client.has_space(Space::Personal) {
            return Err(Error::Unsupported);
        }
        client.page(Space::Personal, Collection::Home, 0, current)
    });
    match page {
        Ok(page) => Ok(Account {
            source: Arc::new(Source::Nas(Box::new(client))),
            first_pages: [Some(Ok(page)), None, None],
            remembered: None,
        }),
        Err(error) => {
            if fresh && !error.requires_sign_in() {
                client.logout();
            }
            Err(error)
        }
    }
}
impl Work {
    pub fn new() -> Self {
        let (request, incoming) = mpsc::sync_channel(6);
        let (response, reply) = mpsc::sync_channel(6);
        let generation = Arc::new(AtomicU64::new(1));
        let session = Arc::new(AtomicU64::new(1));
        let next = generation.clone();
        std::thread::Builder::new()
            .name("uxphotos-library".into())
            .spawn(move || {
                let mut videos: Option<VideoCatalog> = None;
                while let Ok((id, request)) = incoming.recv() {
                    let current = || next.load(Ordering::Acquire) == id;
                    if let Request::Logout(source) = request {
                        videos = None;
                        if let Source::Nas(client) = &*source {
                            client.logout();
                        }
                        continue;
                    }
                    if !current() {
                        continue;
                    }
                    let fresh = matches!(request, Request::Login { .. });
                    let answer = match request {
                        Request::Test(address) => Reply::Test(Client::test(&address)),
                        Request::InspectCertificate(address) => {
                            let result = crate::nas_tls::probe(&address);
                            crate::runtime::log(
                                "tls",
                                &format!("Certificate review outcome={:?}", result.as_ref().err()),
                            );
                            Reply::Certificate(address, result)
                        }
                        Request::Login {
                            server,
                            user,
                            password,
                            otp,
                            trust,
                            ticket,
                        } => Reply::Login(
                            AccountClient::login(
                                server,
                                user,
                                &password,
                                &otp,
                                trust,
                                ticket.as_ref(),
                                &current,
                            )
                            .and_then(|client| open_account(client, &current, true))
                            .map(|mut account| {
                                account.remembered = ticket.map(|ticket| (ticket, password));
                                account
                            }),
                        ),
                        Request::Phone {
                            server,
                            user,
                            password,
                            otp,
                            trust,
                            ticket,
                        } => Reply::Phone(
                            AccountClient::login(
                                server,
                                user,
                                &password,
                                &otp,
                                trust,
                                ticket.as_ref(),
                                &current,
                            )
                            .and_then(|client| open_account(client, &current, true))
                            .map(|account| PhoneAccount {
                                account,
                                remembered: ticket.map(|ticket| (ticket, password)),
                            }),
                        ),
                        Request::Resume {
                            server,
                            user,
                            ticket,
                            trust_device,
                            otp,
                        } => Reply::Login(
                            AccountClient::restore(
                                server,
                                user,
                                ticket,
                                trust_device,
                                &current,
                                &otp,
                            )
                            .and_then(|client| open_account(client, &current, false)),
                        ),
                        Request::Page { source, query, .. }
                            if query.collection == Collection::Videos =>
                        {
                            let catalog = || {
                                VideoCatalog::scan(
                                    &source,
                                    query.space,
                                    |offset| {
                                        source.page(
                                            query.space,
                                            Collection::Videos,
                                            offset,
                                            SortOrder::Newest,
                                            query.retry_scope && offset == 0,
                                            &current,
                                        )
                                    },
                                    &current,
                                )
                            };
                            let fresh = videos.as_ref().is_some_and(|db| {
                                db.source.ptr_eq(&Arc::downgrade(&source))
                                    && db.space == query.space
                                    && (query.offset > 0
                                        || db.loaded.elapsed() < Duration::from_secs(90))
                            });
                            let result = if fresh {
                                Ok(videos.as_ref().unwrap())
                            } else {
                                catalog().map(|db| &*videos.insert(db))
                            };
                            Reply::Page(result.and_then(|db| db.page(query.sort, query.offset)))
                        }
                        Request::Page {
                            source,
                            query,
                            index,
                            grouping,
                        } if matches!(
                            query.collection,
                            Collection::Places | Collection::Place(_)
                        ) =>
                        {
                            Reply::Page(source.location_page(
                                query,
                                index.as_deref(),
                                grouping,
                                &current,
                            ))
                        }
                        Request::Page {
                            source,
                            query,
                            index,
                            ..
                        } => Reply::Page(source.ordered_page(query, &current).map(|mut page| {
                            if let Some(path) = index {
                                crate::library_index::fill_locations(
                                    &path,
                                    &mut page.items,
                                    &current,
                                );
                            }
                            page
                        })),
                        Request::Indexed {
                            path,
                            source,
                            filter,
                            sort,
                            offset,
                            before,
                        } => Reply::Page(crate::library_index::page_slice(
                            &path,
                            &source,
                            filter,
                            sort,
                            offset..before.unwrap_or(offset + crate::library_index::PAGE),
                            &current,
                        )),
                        Request::GalleryYears { path, filter, sort } => {
                            let started = Instant::now();
                            let result = crate::library_index::gallery_years(&path, filter, sort);
                            crate::runtime::phase("Year index SQLite lookup", started);
                            Reply::GalleryYears(filter, sort, result)
                        }
                        Request::Health(source, address) => {
                            Reply::Health(match source.as_deref() {
                                Some(Source::Nas(client)) => {
                                    client.request(&current, |client| client.health(&current))
                                }
                                Some(Source::Demo(_)) => Ok(()),
                                None => Client::test(&address),
                            })
                        }
                        Request::LocalCheck(address) => {
                            let result = if crate::network::direct_lan(&address).is_some() {
                                Client::test(&address)
                            } else {
                                Err(Error::LocalOnly)
                            };
                            Reply::LocalCheck(address, result)
                        }
                        Request::Logout(_) => unreachable!(),
                    };
                    if current() {
                        if response.send((id, answer)).is_err() {
                            break;
                        }
                    } else {
                        let new_account = match answer {
                            Reply::Login(Ok(account)) if fresh => Some(account),
                            Reply::Phone(Ok(phone)) => Some(phone.account),
                            _ => None,
                        };
                        if let Some(account) = new_account {
                            if let Source::Nas(client) = &*account.source {
                                client.logout();
                            }
                        }
                    }
                }
            })
            .expect("metadata worker");
        let (finished, images) = mpsc::sync_channel(2);
        let queue = Arc::new((Mutex::new(ImageQueue::default()), Condvar::new()));
        let full_decode = Arc::new(Mutex::new(()));
        let image_io = Arc::new(ImageIo::default());
        for i in 0..2 {
            let (jobs, finished, active) = (queue.clone(), finished.clone(), session.clone());
            let full_decode = full_decode.clone();
            let image_io = image_io.clone();
            std::thread::Builder::new()
                .name(format!("uxphotos-image-{i}"))
                .spawn(move || loop {
                    let job = {
                        let (state, notify) = &*jobs;
                        let mut state = notify.wait_while(state.lock().unwrap(),
                            |state| !state.closed && state.pending.is_empty()).unwrap();
                        if state.closed { break; }
                        let job = state.pending.pop_front().unwrap();
                        state.active.insert((job.generation, job.key.clone()));
                        job
                    };
                    let current = || {
                        active.load(Ordering::Acquire) == job.generation
                            && jobs.0.lock().unwrap().wanted.contains(&job.key)
                    };
                    let mut decode_ms = 0.0;
                    let start = Instant::now();
                    let _full = (job.key.1 == Quality::Full).then(|| full_decode.lock().unwrap());
                    let mut consume = |bytes: &[u8], from_disk| {
                            if !current() {
                                return Err(Error::Cancelled);
                            }
                            let now = Instant::now();
                            let decoded = decode(bytes, job.limit, job.gpu);
                            decode_ms = now.elapsed().as_secs_f64() * 1000.0;
                            if let Ok(image) = &decoded {
                                crate::runtime::log("decode", &format!(
                                    "quality={:?} disk={from_disk} queue_ms={} fetch_ms={} bytes={} decode_ms={decode_ms:.1} output={}x{}",
                                    job.key.1, start.duration_since(job.queued_at).as_millis(),
                                    now.duration_since(start).as_millis(), bytes.len(), image.width(), image.height()
                                ));
                            }
                            if current() {
                                decoded
                            } else {
                                Err(Error::Cancelled)
                            }
                    };
                    let result = if current() {
                        let entry = job.cache.as_deref().and_then(|cache| cache.entry(&job.key).map(|path| (cache, path)));
                        let cached = entry.as_ref().and_then(|(cache, path)| cache.read(path))
                            .and_then(|bytes| consume(&bytes, true).ok());
                        if let Some(image) = cached {
                            image_io.disk.fetch_add(1, Ordering::Relaxed);
                            Ok(image)
                        } else if current() {
                            if matches!(&*job.source, Source::Nas(_)) {
                                image_io.nas.fetch_add(1, Ordering::Relaxed);
                            }
                            job.source.image(&job.key, &current).and_then(|bytes| {
                                let image = consume(&bytes, false)?;
                                if let Some((cache, path)) = &entry {
                                    if let Err(error) = cache.put(path, &bytes, &current) {
                                        crate::runtime::log("cache", &format!("Thumbnail write failed {}", crate::runtime::error_code(&error)));
                                    }
                                }
                                Ok(image)
                            })
                        } else {
                            Err(Error::Cancelled)
                        }
                    } else {
                        Err(Error::Cancelled)
                    };
                    if finished
                        .send(ImageReply {
                            generation: job.generation,
                            key: job.key,
                            result,
                            decode_ms,
                        })
                        .is_err()
                    {
                        break;
                    }
                })
                .expect("image worker");
        }
        Self {
            request,
            reply,
            queue,
            images,
            generation,
            session,
            failed: HashMap::new(),
            cache_hits: 0,
            cache_requests: 0,
            image_io,
            thumbnails: None,
        }
    }

    pub fn thumbnail_account(&mut self, index: Option<&std::path::Path>) {
        self.thumbnails = index
            .and_then(crate::thumbnail_cache::Cache::new)
            .map(Arc::new);
    }

    pub fn clear_thumbnails(&self, directory: &std::path::Path) -> std::io::Result<()> {
        match &self.thumbnails {
            Some(cache) => cache.clear(),
            None => crate::thumbnail_cache::clear(&directory.join("thumbnails")),
        }
    }

    pub fn image_io(&self) -> (u64, u64) {
        (
            self.image_io.disk.load(Ordering::Relaxed),
            self.image_io.nas.load(Ordering::Relaxed),
        )
    }

    pub fn invalidate_page(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn clear_images(&mut self) {
        self.session.fetch_add(1, Ordering::AcqRel);
        self.failed.clear();
        self.clear_wanted();
    }

    pub fn clear_wanted(&self) {
        let mut queue = self.queue.0.lock().unwrap();
        queue.pending.clear();
        queue.wanted.clear();
    }

    pub fn send(&self, req: Request) -> bool {
        if let Request::Logout(source) = &req {
            if let Source::Nas(client) = &**source {
                client.stop();
            }
        }
        self.request
            .try_send((self.generation.load(Ordering::Acquire), req))
            .is_ok()
    }

    pub fn schedule(
        &mut self,
        source: &Arc<Source>,
        items: &[ImageKey],
        has_image: impl Fn(&ImageKey) -> bool,
        max_texture: u32,
        drawable: u32,
        memory_low: bool,
    ) {
        let now = Instant::now();
        let (queue, notify) = &*self.queue;
        let mut queue = queue.lock().unwrap();
        let next: HashSet<_> = items.iter().take(38).cloned().collect();
        let novel = next.difference(&queue.wanted);
        let hits = novel.clone().filter(|key| has_image(key)).count() as u64;
        let requested = novel.count() as u64;
        self.cache_hits += hits;
        self.cache_requests += requested;
        if requested > 0 {
            crate::runtime::log(
                "cache",
                &format!("Image demand cache_hits={hits} misses={}", requested - hits),
            );
        }
        queue.wanted = next;
        let mut previous = std::mem::take(&mut queue.pending);
        let generation = self.session.load(Ordering::Acquire);
        let mut distinct = HashSet::new();
        for key in items.iter().take(38).filter(|key| distinct.insert(*key)) {
            if queue.active.contains(&(generation, key.clone()))
                || self.failed.contains_key(key)
                || has_image(key)
            {
                continue;
            }
            let limit = match key.1 {
                Quality::Card => 384,
                Quality::Medium => 720,
                Quality::Preview => 1920,
                Quality::Full => 3840,
            }
            .min(max_texture)
            .min(drawable);
            let gpu = match key.1 {
                Quality::Card => Some((max_texture.min(640), 640 * 240 * 4)),
                Quality::Preview => Some((max_texture.min(4096), preview_budget(memory_low))),
                Quality::Full => Some((max_texture.min(4096), 32 << 20)),
                _ => None,
            };
            let job = ImageJob {
                generation,
                source: source.clone(),
                key: key.clone(),
                limit,
                gpu,
                cache: self.thumbnails.clone(),
                queued_at: previous
                    .iter()
                    .position(|job| job.key == *key)
                    .and_then(|index| previous.remove(index))
                    .map_or(now, |job| job.queued_at),
            };
            queue.pending.push_back(job);
            if queue.pending.len() >= 12 {
                break;
            }
        }
        notify.notify_all();
    }

    pub fn retry_visible(&mut self, now: Instant) -> bool {
        let queue = self.queue.0.lock().unwrap();
        let old = self.failed.len();
        self.failed.retain(|key, (error, at)| {
            queue.wanted.contains(key)
                && (!matches!(error, Error::Network | Error::Image)
                    || now.saturating_duration_since(*at) < Duration::from_secs(25))
        });
        old != self.failed.len()
    }

    pub fn next_image(&mut self) -> Option<ImageReply> {
        while let Ok(image) = self.images.try_recv() {
            let mut queue = self.queue.0.lock().unwrap();
            queue.active.remove(&(image.generation, image.key.clone()));
            if image.generation != self.session.load(Ordering::Acquire)
                || !queue.wanted.contains(&image.key)
            {
                continue;
            }
            drop(queue);
            if let Err(err) = image.result {
                if err != Error::Cancelled {
                    self.failed.insert(image.key.clone(), (err, Instant::now()));
                }
            }
            return Some(image);
        }
        None
    }
}

fn preview_budget(memory_low: bool) -> usize {
    if memory_low {
        10 << 20
    } else {
        17 << 20
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        self.queue.0.lock().unwrap().closed = true;
        self.queue.1.notify_all();
    }
}

fn decode(bytes: &[u8], bound: u32, gpu: Option<(u32, usize)>) -> Result<RgbaImage, Error> {
    let started = Instant::now();
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| Error::Image)?;
    let detected = Instant::now();
    if reader.format() == Some(image::ImageFormat::Jpeg) {
        if let Some(jpeg) = direct_jpeg(bytes, bound, gpu, ms(detected - started))? {
            return Ok(jpeg);
        }
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    limits.max_alloc = Some(75 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| Error::Image)?;
    let headers = Instant::now();
    let (w, h) = decoder.dimensions();
    crate::runtime::log(
        "image",
        &format!("Source image {w}x{h} decode_bound={bound}"),
    );
    let max_pixels = match bound {
        1..=640 => 4_000_000,
        641..=1920 => 12_000_000,
        _ => 18_000_000,
    };
    if w == 0
        || h == 0
        || u64::from(w) * u64::from(h) > max_pixels
        || decoder.total_bytes() > 72 * 1024 * 1024
    {
        return Err(Error::Image);
    }
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let oriented_metadata = Instant::now();
    let mut image = image::DynamicImage::from_decoder(decoder).map_err(|_| Error::Image)?;
    let decoded = Instant::now();
    image.apply_orientation(orientation);
    crate::runtime::log("decode", &format!(
        "format_ms={:.2} header_ms={:.2} exif_ms={:.2} entropy_and_color_ms={:.2} orientation_ms={:.2}",
        ms(detected - started), ms(headers - detected), ms(oriented_metadata - headers),
        ms(decoded - oriented_metadata), ms(decoded.elapsed())
    ));
    Ok(display_scaled(image, bound, gpu))
}

fn direct_jpeg(
    bytes: &[u8],
    bound: u32,
    gpu: Option<(u32, usize)>,
    format_ms: f64,
) -> Result<Option<RgbaImage>, Error> {
    use image::{metadata::Orientation, DynamicImage};
    use zune_core::{colorspace::ColorSpace, options::DecoderOptions};
    let start = Instant::now();
    let options = DecoderOptions::default()
        .set_max_width(12_000)
        .set_max_height(12_000)
        .jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut jpeg = zune_jpeg::JpegDecoder::new_with_options(bytes, options);
    if jpeg.decode_headers().is_err() {
        return Ok(None);
    }
    let headers = Instant::now();
    let info = jpeg.info().ok_or(Error::Image)?;
    let (w, h) = (u32::from(info.width), u32::from(info.height));
    if w.max(h) > 2 * bound && !fits_gpu(w, h, gpu) {
        if let Ok(Some(scaled)) = scaled_jpeg(bytes, bound, gpu) {
            return Ok(Some(scaled));
        }
    }
    if jpeg.get_input_colorspace() != Some(ColorSpace::YCbCr)
        || jpeg.get_output_colorspace() != Some(ColorSpace::RGBA)
    {
        return Ok(None);
    }
    let max_pixels = match bound {
        1..=640 => 4_000_000,
        641..=1920 => 12_000_000,
        _ => 18_000_000,
    };
    if u64::from(w) * u64::from(h) > max_pixels {
        return Err(Error::Image);
    }
    let orientation = jpeg
        .exif()
        .and_then(|exif| Orientation::from_exif_chunk(exif))
        .unwrap_or(Orientation::NoTransforms);
    let exif = Instant::now();
    let mut pixels = vec![0; jpeg.output_buffer_size().ok_or(Error::Image)?];
    let allocated = Instant::now();
    jpeg.decode_into(&mut pixels).map_err(|_| Error::Image)?;
    let color = Instant::now();
    let mut image =
        DynamicImage::ImageRgba8(RgbaImage::from_raw(w, h, pixels).ok_or(Error::Image)?);
    image.apply_orientation(orientation);
    crate::runtime::log("decode", &format!(
        "JPEG RGBA {w}x{h} format_ms={format_ms:.2} header_ms={:.2} exif_ms={:.2} rgba_alloc_ms={:.2} entropy_and_color_ms={:.2} orientation_ms={:.2}",
        ms(headers-start), ms(exif-headers), ms(allocated-exif), ms(color-allocated), ms(color.elapsed())
    ));
    Ok(Some(display_scaled(image, bound, gpu)))
}

fn scaled_jpeg(
    bytes: &[u8],
    bound: u32,
    gpu: Option<(u32, usize)>,
) -> Result<Option<RgbaImage>, Error> {
    use image::{metadata::Orientation, DynamicImage};
    use jpeg_decoder::{CodingProcess, Decoder, PixelFormat};
    let mut decoder = Decoder::new(Cursor::new(bytes));
    let start = Instant::now();
    decoder.set_max_decoding_buffer_size(48 * 1024 * 1024);
    decoder.read_info().map_err(|_| Error::Image)?;
    let info = decoder.info().ok_or(Error::Image)?;
    let header_ms = ms(start.elapsed());
    let max_pixels = if info.coding_process == CodingProcess::DctSequential {
        24_000_000
    } else {
        12_000_000
    };
    let pixels = u64::from(info.width) * u64::from(info.height);
    if pixels == 0 || pixels > max_pixels || info.width > 12_000 || info.height > 12_000 {
        return Err(Error::Image);
    }
    if !matches!(info.pixel_format, PixelFormat::RGB24 | PixelFormat::L8)
        || (u32::from(info.width.max(info.height)) <= bound * 2)
        || fits_gpu(u32::from(info.width), u32::from(info.height), gpu)
    {
        return Ok(None);
    }
    let (w, h) = decoder
        .scale(bound as u16, bound as u16)
        .map_err(|_| Error::Image)?;
    let begin_decode = Instant::now();
    let decoded = decoder.decode().map_err(|_| Error::Image)?;
    let begin_exif = Instant::now();
    let orientation = decoder
        .exif_data()
        .and_then(Orientation::from_exif_chunk)
        .unwrap_or(Orientation::NoTransforms);
    let begin_orientation = Instant::now();
    crate::runtime::log(
        "image",
        &format!(
            "JPEG {}x{} decoder-scaled to {w}x{h} header_ms={header_ms:.2} entropy_and_color_ms={:.2} exif_ms={:.2}",
            info.width, info.height, ms(begin_exif-begin_decode), ms(begin_orientation-begin_exif)
        ),
    );
    let (w, h) = (u32::from(w), u32::from(h));
    let mut image = match info.pixel_format {
        PixelFormat::RGB24 => image::RgbImage::from_raw(w, h, decoded).map(DynamicImage::ImageRgb8),
        PixelFormat::L8 => image::GrayImage::from_raw(w, h, decoded).map(DynamicImage::ImageLuma8),
        _ => None,
    }
    .ok_or(Error::Image)?;
    image.apply_orientation(orientation);
    crate::runtime::log(
        "decode",
        &format!("orientation_ms={:.2}", ms(begin_orientation.elapsed())),
    );
    Ok(Some(display_scaled(image, bound, gpu)))
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn fits_gpu(w: u32, h: u32, gpu: Option<(u32, usize)>) -> bool {
    gpu.is_some_and(|(max, bytes)| {
        w <= max && h <= max && u64::from(w) * u64::from(h) * 4 <= bytes as u64
    })
}

fn display_scaled(image: image::DynamicImage, bound: u32, gpu: Option<(u32, usize)>) -> RgbaImage {
    let short = if bound > 1920 {
        (bound * 9 / 16).max(1920)
    } else {
        bound
    };
    let (target_w, target_h) = if image.width() >= image.height() {
        (bound, short)
    } else {
        (short, bound)
    };
    let (w, h) = (image.width(), image.height());
    let out = if fits_gpu(w, h, gpu) {
        (w, h)
    } else {
        crate::image_scale::fit(w, h, (target_w, target_h))
    };
    let convert = Instant::now();
    let rgba = image.into_rgba8();
    let resize = Instant::now();
    let result = crate::image_scale::reduce(rgba, out.0, out.1);
    let source_bytes = u64::from(w) * u64::from(h) * 4;
    let resized_bytes = if out == (w, h) {
        0
    } else {
        4 * (u64::from(out.0) * u64::from(h) + u64::from(out.0) * u64::from(out.1))
    };
    let peak_estimate = source_bytes + resized_bytes;
    crate::runtime::log("image", &format!(
        "rgba_ms={:.2} resize_ms={:.2} texture={}x{} cpu_resized={} rgba_working_buffers_estimate_bytes={peak_estimate}",
        ms(resize-convert), ms(resize.elapsed()), out.0, out.1, out != (w,h)
    ));
    result
}

pub fn image_benchmark(
    panoramas_only: bool,
    comparison: Option<&std::path::Path>,
) -> Result<(), String> {
    use image::{codecs::jpeg::JpegEncoder, imageops::FilterType};
    let cases = [
        ("thumb", 320, 240, 384, 640, 600 * 1024),
        ("thumb-wide", 427, 240, 384, 640, 600 * 1024),
        ("thumb-panorama", 606, 240, 384, 640, 600 * 1024),
        ("landscape", 1707, 1280, 1920, 4096, 17 * 1024 * 1024),
        ("portrait", 1280, 1707, 1920, 4096, 17 * 1024 * 1024),
        ("near-target", 1925, 1280, 1920, 4096, preview_budget(true)),
        ("panorama-a", 2926, 1280, 1920, 4096, 17 * 1024 * 1024),
        ("panorama-b", 3234, 1280, 1920, 4096, 17 * 1024 * 1024),
        ("4k", 3840, 2160, 1920, 4096, 17 * 1024 * 1024),
        ("oversized", 5000, 1350, 1920, 4096, 17 * 1024 * 1024),
    ];
    println!("Synthetic JPEG CPU benchmark in milliseconds. GPU upload and display excluded.");
    if let Some(directory) = comparison {
        std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    }
    println!("case source baseline_decode_ms baseline_total_ms triangle_only_ms area_only_ms new_total_ms texture rgba_bytes");
    for (name, w, h, bound, gpu_max, gpu_bytes) in cases {
        if panoramas_only && !name.starts_with("panorama-") && name != "near-target" {
            continue;
        }
        let src = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + 3 * y) % 256) as u8])
        });
        let mut bytes = Vec::new();
        JpegEncoder::new_with_quality(&mut bytes, 86)
            .encode_image(&src)
            .map_err(|e| e.to_string())?;
        drop(src);
        let start = Instant::now();
        let baseline = if w.max(h) > 2 * bound {
            let mut jpeg = jpeg_decoder::Decoder::new(Cursor::new(&bytes));
            let (w, h) = jpeg
                .scale(bound as u16, bound as u16)
                .map_err(|e| e.to_string())?;
            let rgb = jpeg.decode().map_err(|e| e.to_string())?;
            let image =
                image::RgbImage::from_raw(u32::from(w), u32::from(h), rgb).ok_or("JPEG pixels")?;
            image::DynamicImage::ImageRgb8(image)
        } else {
            image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg)
                .map_err(|e| e.to_string())?
        };
        let (bw, bh) = (baseline.width(), baseline.height());
        let triangle = Instant::now();
        let old_decode_ms = ms(triangle - start);
        let (old_image, triangle_ms) = if bw.max(bh) > bound {
            let scaled = baseline.resize(bound, bound, FilterType::Triangle);
            let triangle_ms = ms(triangle.elapsed());
            (scaled.into_rgba8(), triangle_ms)
        } else {
            (baseline.to_rgba8(), 0.0)
        };
        let old_ms = ms(start.elapsed());
        std::hint::black_box(&old_image);
        let rgba = baseline.into_rgba8();
        let (aw, ah) = crate::image_scale::fit(bw, bh, (bound, bound));
        let area = Instant::now();
        let area_image = crate::image_scale::reduce(rgba, aw, ah);
        std::hint::black_box(&area_image);
        let area_ms = if (aw, ah) != (bw, bh) {
            ms(area.elapsed())
        } else {
            0.0
        };
        if let Some(directory) = comparison {
            old_image
                .save(directory.join(format!("{name}-triangle.png")))
                .map_err(|e| e.to_string())?;
            area_image
                .save(directory.join(format!("{name}-area.png")))
                .map_err(|e| e.to_string())?;
        }
        drop((old_image, area_image));
        if name == "near-target" {
            let start = Instant::now();
            let previous = decode(&bytes, bound, None).map_err(|error| format!("{error:?}"))?;
            println!(
                "near-target 1.0.8 pressed-memory policy {:.2} ms {}x{}",
                ms(start.elapsed()),
                previous.width(),
                previous.height()
            );
        }
        let start = Instant::now();
        let image = decode(&bytes, bound, Some((gpu_max, gpu_bytes)))
            .map_err(|e| format!("{name} {e:?}"))?;
        println!(
            "{name} {w}x{h} {old_decode_ms:.2} {old_ms:.2} {triangle_ms:.2} {area_ms:.2} {:.2} {}x{} {}",
            ms(start.elapsed()),
            image.width(),
            image.height(),
            image.as_raw().len()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_target_preview_preserves_pixels_when_the_pressure_budget_allows_it() {
        let source = image::RgbImage::new(1925, 1280);
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut bytes)
            .encode_image(&source)
            .unwrap();
        let retained = decode(&bytes, 1920, Some((4096, preview_budget(true)))).unwrap();
        assert_eq!(retained.dimensions(), (1925, 1280));
        assert_eq!(
            decode(&bytes, 1920, Some((1920, preview_budget(true))))
                .unwrap()
                .width(),
            1920
        );
    }

    #[test]
    fn progressive_jpeg_keeps_color_and_applies_exif_in_the_direct_rgba_path() {
        let fixture = include_bytes!("../assets/test/progressive-oriented.jpg");
        let rgba = super::direct_jpeg(fixture, 1920, Some((4096, 1 << 20)), 0.0)
            .unwrap()
            .unwrap();
        assert_eq!(rgba.dimensions(), (48, 80));
        assert!(rgba.get_pixel(24, 10)[0] > 180);
        assert!(rgba.get_pixel(24, 70)[2] > 180);
        assert_eq!(rgba.get_pixel(24, 10)[3], 255);
    }
    #[test]
    fn bounded_decode_accepts_portrait_and_rejects_garbage() {
        let portrait = decode(demo::PHOTOS[4], 200, None).unwrap();
        assert_eq!(portrait.height(), 200);
        assert!(portrait.width() < 200);
        assert_eq!(decode(b"broken", 128, None).unwrap_err(), Error::Image);
    }

    #[test]
    fn obsolete_image_replies_cannot_replace_active_work() {
        let (request, _requests) = mpsc::sync_channel(1);
        let (_replies, reply) = mpsc::sync_channel(1);
        let (completed, images) = mpsc::sync_channel(3);
        let selected = ImageKey(demo::image(4), Quality::Preview);
        let stale = ImageKey(demo::image(0), Quality::Preview);
        let mut work = Work {
            request,
            reply,
            images,
            queue: Arc::new((
                Mutex::new(ImageQueue {
                    wanted: HashSet::from([selected.clone()]),
                    ..Default::default()
                }),
                Condvar::new(),
            )),
            generation: Arc::new(AtomicU64::new(1)),
            session: Arc::new(AtomicU64::new(2)),
            failed: HashMap::new(),
            cache_hits: 0,
            cache_requests: 0,
            image_io: Arc::new(ImageIo::default()),
            thumbnails: None,
        };
        for (generation, key) in [(1, selected.clone()), (2, stale), (2, selected.clone())] {
            completed
                .send(ImageReply {
                    generation,
                    key,
                    result: Ok(RgbaImage::new(2, 2)),
                    decode_ms: 0.0,
                })
                .unwrap();
        }
        assert_eq!(work.next_image().unwrap().key, selected);
        assert!(work.next_image().is_none());
    }
}
#[test]
fn combined_catalog_keeps_equal_ids_in_their_authorized_lanes() {
    let source = Source::Demo(AtomicBool::new(false));
    let read = |collection, next| {
        source
            .page(
                Space::Personal,
                collection,
                next,
                SortOrder::Newest,
                false,
                &|| true,
            )
            .unwrap()
    };
    let first = read(Collection::Albums, 0);
    assert_eq!(first.items[0].id, first.items[1].id);
    assert_eq!(first.items[0].space, Space::Personal);
    assert_eq!(first.items[1].space, Space::Received);
    let next = read(Collection::Albums, first.next.unwrap());
    assert!(next.items[0].id > first.items[0].id);
    assert!(read(Collection::OwnAlbums, 0)
        .items
        .iter()
        .all(|i| i.space == Space::Personal));
    assert!(read(Collection::ReceivedAlbums, 0)
        .items
        .iter()
        .all(|i| i.space == Space::Received));
}
