use crate::{
    model::{ImageKey, Quality, Space},
    runtime,
};
use std::{
    collections::VecDeque,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime},
};

const CAPACITY: u64 = 32 * 1024 * 1024;
const MAX_FILE: u64 = 512 * 1024;
const MAX_ENTRIES: usize = 4096;
const MAX_AGE: Duration = Duration::from_secs(7 * 86_400);

pub struct Cache {
    directory: PathBuf,
    account: String,
    inventory: Mutex<Option<Inventory>>,
}

#[derive(Default)]
struct Inventory {
    bytes: u64,
    files: VecDeque<(PathBuf, u64)>,
}

impl Cache {
    pub fn new(index: &Path) -> Option<Self> {
        let parent = index.parent()?;
        if crate::sdl::TV && !runtime::tv_persistent_path(parent) {
            return None;
        }
        Some(Self {
            directory: parent.join("thumbnails"),
            account: index.file_stem()?.to_str()?.into(),
            inventory: Mutex::new(None),
        })
    }

    pub fn entry(&self, key: &ImageKey) -> Option<PathBuf> {
        if !matches!(key.1, Quality::Card | Quality::Medium)
            || key.0.demo.is_some()
            || key.0.space == Space::Received
            || key.0.share.is_some()
            || key.0.cache_key.is_empty()
        {
            return None;
        }
        let mut digest = ring::digest::Context::new(&ring::digest::SHA256);
        digest.update(self.account.as_bytes());
        digest.update(if key.1 == Quality::Card { b"C" } else { b"M" });
        digest.update(&serde_json::to_vec(&key.0).ok()?);
        let name: String = digest
            .finish()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Some(self.directory.join(name))
    }

    pub fn read(&self, path: &Path) -> Option<Vec<u8>> {
        if !runtime::existing_private(&self.directory) {
            return None;
        }
        let info = fs::symlink_metadata(path).ok()?;
        if !info.is_file()
            || info.len() > MAX_FILE
            || info.modified().ok()?.elapsed().ok()? > MAX_AGE
        {
            return None;
        }
        let mut bytes = Vec::with_capacity(info.len() as usize);
        fs::File::open(path)
            .ok()?
            .take(MAX_FILE + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        (bytes.len() as u64 <= MAX_FILE).then_some(bytes)
    }

    pub fn put(&self, path: &Path, bytes: &[u8], current: &dyn Fn() -> bool) -> io::Result<()> {
        let size = bytes.len() as u64;
        if size == 0 || size > MAX_FILE {
            return Ok(());
        }
        let mut guard = self.inventory.lock().unwrap();
        if !current() {
            return Ok(());
        }
        if !runtime::private_directory(&self.directory)
            || !runtime::existing_private(&self.directory)
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if guard.is_none() {
            *guard = Some(Inventory::open(&self.directory)?);
        }
        let inventory = guard.as_mut().unwrap();
        if let Some(position) = inventory.files.iter().position(|(file, _)| file == path) {
            inventory.remove(position)?;
        }
        while inventory.bytes.saturating_add(size) > CAPACITY
            || inventory.files.len() >= MAX_ENTRIES
        {
            inventory.remove(0)?;
        }
        runtime::save_private(path, bytes)?;
        inventory.bytes += size;
        inventory.files.push_back((path.into(), size));
        Ok(())
    }

    pub fn clear(&self) -> io::Result<()> {
        let mut guard = self.inventory.lock().unwrap();
        let result = clear(&self.directory);
        *guard = None;
        result
    }
}

impl Inventory {
    fn open(directory: &Path) -> io::Result<Self> {
        let mut files = Vec::new();
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            if !entry.file_type()?.is_file() || !cache_file(&entry.file_name()) {
                continue;
            }
            let info = entry.metadata()?;
            files.push((
                info.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                entry.path(),
                info.len(),
            ));
        }
        files.sort_unstable_by_key(|(time, _, _)| *time);
        Ok(Self {
            bytes: files.iter().map(|(_, _, bytes)| *bytes).sum(),
            files: files
                .into_iter()
                .map(|(_, path, bytes)| (path, bytes))
                .collect(),
        })
    }

    fn remove(&mut self, position: usize) -> io::Result<()> {
        let (file, _) = &self.files[position];
        match fs::remove_file(file) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let (_, size) = self.files.remove(position).unwrap();
        self.bytes -= size;
        Ok(())
    }
}

fn cache_file(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| name.len() == 64 && name.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

pub fn clear(directory: &Path) -> io::Result<()> {
    match fs::symlink_metadata(directory) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => {
            result?;
        }
    }
    if !runtime::existing_private(directory) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if entry.file_type()?.is_file() && cache_file(&entry.file_name()) {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn compressed_entries_survive_reopen_and_are_scoped_and_cleared() {
    let root = std::env::temp_dir().join(format!("uxphotos-thumbs-{}", std::process::id()));
    assert!(runtime::private_directory(&root));
    let index = crate::library_index::path(&root, "https://nas.test/", "one");
    let other = crate::library_index::path(&root, "https://nas.test/", "two");
    let mut image = crate::demo::image(4);
    image.demo = None;
    image.cache_key = "original-cache-key".into();
    let key = ImageKey(image.clone(), Quality::Card);
    let path = Cache::new(&index).unwrap().entry(&key).unwrap();
    Cache::new(&index)
        .unwrap()
        .put(&path, crate::demo::PHOTOS[4], &|| true)
        .unwrap();
    let cache = Cache::new(&index).unwrap();
    assert_eq!(cache.read(&path).as_deref(), Some(crate::demo::PHOTOS[4]));
    let other = Cache::new(&other).unwrap();
    assert!(other.read(&other.entry(&key).unwrap()).is_none());
    assert!(cache
        .entry(&ImageKey(image.clone(), Quality::Full))
        .is_none());
    image.space = Space::Received;
    assert!(cache.entry(&ImageKey(image, Quality::Card)).is_none());
    cache.clear().unwrap();
    cache.put(&path, b"inactive job", &|| false).unwrap();
    assert!(cache.read(&path).is_none());
    fs::remove_dir_all(&root).unwrap();
}
