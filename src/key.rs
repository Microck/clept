//! The key to the history on disk, in Windows' Credential Manager. Windows encrypts it with the
//! user's sign-in, so another user, or somebody with only the disk, cannot read it. Programs that run
//! as the same user can.

use std::io::Error;
use std::ptr::{null_mut, slice_from_raw_parts};

use windows_sys::Win32::Foundation::{ERROR_NOT_FOUND, GetLastError};
use windows_sys::Win32::Security::Credentials::*;
use windows_sys::core::{PCWSTR, w};

use crate::files::Secret;

/// What Credential Manager shows it as.
const NAME: PCWSTR = w!("Clept history key");

/// None when there is none yet.
pub fn load() -> Result<Option<Secret>, Error> {
    let mut found: *mut CREDENTIALW = null_mut();
    unsafe {
        if CredReadW(NAME, CRED_TYPE_GENERIC, 0, &mut found) == 0 {
            return if GetLastError() == ERROR_NOT_FOUND { Ok(None) } else { Err(Error::last_os_error()) };
        }
        let bytes = &*slice_from_raw_parts((*found).CredentialBlob, (*found).CredentialBlobSize as usize);
        let secret = bytes.try_into().map(Secret).map_err(|_| Error::other("the key has the wrong length"));
        CredFree(found.cast());
        secret.map(Some)
    }
}

/// Makes a new key. Whatever the old one encrypted can no longer be read.
pub fn create() -> Result<Secret, Error> {
    let mut secret = Secret::random();
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: NAME.cast_mut(),
        CredentialBlobSize: secret.0.len() as u32,
        CredentialBlob: secret.0.as_mut_ptr(),
        // Not copied to the user's other PCs, as the history is not either.
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    if unsafe { CredWriteW(&credential, 0) } == 0 { Err(Error::last_os_error()) } else { Ok(secret) }
}
