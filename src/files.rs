//! Where the history's files are: in a folder, encrypted, or in memory. The Blood core decides what
//! the files are and calls the functions at the end of this file to reach them.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{Aead, Generate, KeyInit};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};

/// A nonce goes before the encrypted bytes and a tag after them.
const NONCE: usize = 24;
const SEALED: usize = NONCE + 16;

const FOLDERS: [&str; 2] = ["clips", "pins"];

/// The key to the files. Each system keeps it in its own store for secrets (src/key.rs).
pub struct Secret(pub [u8; 32]);

impl Secret {
    pub fn random() -> Secret {
        Secret(Key::generate().into())
    }
}

/// Every file is encrypted whole, with a new random nonce each time it is written. XChaCha20 has
/// nonces long enough for that to be safe without counting them.
pub struct Folder {
    dir: PathBuf,
    cipher: XChaCha20Poly1305,
}

pub enum Files {
    Folder(Folder),
    Memory(HashMap<String, Vec<u8>>),
}

impl Files {
    /// Makes the folder if needed.
    pub fn folder(dir: &Path, secret: &Secret) -> Result<Files, Error> {
        for folder in FOLDERS {
            fs::create_dir_all(dir.join(folder))?;
        }
        Ok(Files::Folder(Folder { dir: dir.to_owned(), cipher: XChaCha20Poly1305::new(&secret.0.into()) }))
    }

    pub fn memory() -> Files {
        Files::Memory(HashMap::new())
    }

    /// Waits until nobody else reads or writes the folder, and keeps others out until the answer is
    /// dropped. The system does the same if this process dies. Nobody else sees files in memory.
    pub fn hold(&self) -> Result<Option<File>, Error> {
        let Files::Folder(folder) = self else { return Ok(None) };
        let lock = fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(folder.dir.join("lock"))?;
        lock.lock()?;
        Ok(Some(lock))
    }

    fn size(&self, name: &str) -> Result<usize, Error> {
        match self {
            Files::Folder(folder) => {
                let sealed = fs::metadata(folder.dir.join(name))?.len() as usize;
                sealed.checked_sub(SEALED).ok_or(ErrorKind::InvalidData.into())
            }
            Files::Memory(files) => files.get(name).map(Vec::len).ok_or(ErrorKind::NotFound.into()),
        }
    }

    fn read(&self, name: &str) -> Result<Vec<u8>, Error> {
        match self {
            Files::Folder(folder) => {
                let sealed = fs::read(folder.dir.join(name))?;
                let (nonce, sealed) = sealed.split_at_checked(NONCE).ok_or(ErrorKind::InvalidData)?;
                let nonce = XNonce::try_from(nonce).expect("split at its length");
                folder.cipher.decrypt(&nonce, sealed).map_err(|_| ErrorKind::InvalidData.into())
            }
            Files::Memory(files) => files.get(name).cloned().ok_or(ErrorKind::NotFound.into()),
        }
    }

    fn write(&mut self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        match self {
            Files::Folder(folder) => {
                let nonce = XNonce::generate();
                let mut sealed = nonce.to_vec();
                sealed.extend(folder.cipher.encrypt(&nonce, bytes).map_err(|_| ErrorKind::InvalidInput)?);
                // Moved into place once it is all there. One name is enough while the lock is held,
                // and a crash leaves at most one of them behind.
                let half = folder.dir.join("half-written");
                fs::write(&half, sealed)?;
                fs::rename(half, folder.dir.join(name))
            }
            Files::Memory(files) => {
                files.insert(name.to_owned(), bytes.to_owned());
                Ok(())
            }
        }
    }

    fn list(&self, folder: &str) -> Result<String, Error> {
        match self {
            Files::Folder(at) => {
                let names = fs::read_dir(at.dir.join(folder))?;
                let names = names.map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()));
                Ok(names.collect::<Result<Vec<_>, Error>>()?.join("\n"))
            }
            Files::Memory(files) => {
                let names = files.keys().filter_map(|name| name.strip_prefix(folder)?.strip_prefix('/'));
                Ok(names.collect::<Vec<_>>().join("\n"))
            }
        }
    }

    fn remove(&mut self, name: &str) -> Result<(), Error> {
        match self {
            Files::Folder(folder) => match fs::remove_file(folder.dir.join(name)) {
                Err(why) if why.kind() == ErrorKind::NotFound => Ok(()),
                other => other,
            },
            Files::Memory(files) => {
                files.remove(name);
                Ok(())
            }
        }
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), Error> {
        match self {
            Files::Folder(folder) => fs::rename(folder.dir.join(from), folder.dir.join(to)),
            Files::Memory(files) => {
                let bytes = files.remove(from).ok_or(ErrorKind::NotFound)?;
                files.insert(to.to_owned(), bytes);
                Ok(())
            }
        }
    }
}

/// How many clips a folder holds, without its key.
pub fn count_in(dir: &Path) -> usize {
    let clips = |folder| fs::read_dir(dir.join(folder)).into_iter().flatten().flatten();
    FOLDERS.into_iter().flat_map(clips).filter(|entry| entry.path().extension().is_some_and(|end| end == "clip")).count()
}

/// Deletes the whole history in a folder, pinned clips too, without its key.
pub fn delete_all_in(dir: &Path) -> Result<(), Error> {
    match fs::remove_dir_all(dir) {
        Err(why) if why.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

// ---- what the core calls (core/src/capi.blood) ----------------------------------
//
// `files` is the Files that Store passed to the core, and the core passes slices that are valid for
// the call. An answer below zero says it failed.

unsafe fn text<'a>(start: *const u8, len: usize) -> &'a str {
    std::str::from_utf8(unsafe { bytes(start, len) }).expect("the core's names are UTF-8")
}

unsafe fn bytes<'a>(start: *const u8, len: usize) -> &'a [u8] {
    if len == 0 { &[] } else { unsafe { std::slice::from_raw_parts(start, len) } }
}

/// How long `found` is. It is written to `out` when it fits.
unsafe fn answer(found: Result<impl AsRef<[u8]>, Error>, out: *mut u8, out_len: usize) -> i64 {
    let Ok(found) = found else { return -1 };
    let found = found.as_ref();
    if found.len() <= out_len {
        unsafe { std::ptr::copy_nonoverlapping(found.as_ptr(), out, found.len()) };
    }
    found.len() as i64
}

fn done(result: Result<(), Error>) -> i64 {
    if result.is_ok() { 0 } else { -1 }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn clept_files_size(files: &mut Files, name: *const u8, name_len: usize) -> i64 {
    files.size(unsafe { text(name, name_len) }).map_or(-1, |size| size as i64)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn clept_files_read(files: &mut Files, name: *const u8, name_len: usize, out: *mut u8, out_len: usize) -> i64 {
    unsafe { answer(files.read(text(name, name_len)), out, out_len) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn clept_files_write(files: &mut Files, name: *const u8, name_len: usize, data: *const u8, len: usize) -> i64 {
    done(unsafe { files.write(text(name, name_len), bytes(data, len)) })
}

#[unsafe(no_mangle)]
unsafe extern "C" fn clept_files_list(files: &mut Files, folder: *const u8, folder_len: usize, out: *mut u8, out_len: usize) -> i64 {
    unsafe { answer(files.list(text(folder, folder_len)), out, out_len) }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn clept_files_remove(files: &mut Files, name: *const u8, name_len: usize) -> i64 {
    done(files.remove(unsafe { text(name, name_len) }))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn clept_files_rename(files: &mut Files, from: *const u8, from_len: usize, to: *const u8, to_len: usize) -> i64 {
    done(unsafe { files.rename(text(from, from_len), text(to, to_len)) })
}
