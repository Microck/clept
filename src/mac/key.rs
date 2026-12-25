//! The key to the history on disk, in the user's login keychain. macOS encrypts it with the user's
//! sign-in, and asks the user before it gives it to any other program.

use std::io::Error;
use std::ptr::null_mut;

use objc2_core_foundation::{CFBoolean, CFData, CFDictionary, CFRetained, CFString, CFType};
use objc2_security::*;

use crate::files::Secret;

/// What Keychain Access shows it as.
const NAME: &str = "Clept history key";

/// What finds the item, and `more` about it.
fn item(more: &[(&CFString, &CFType)]) -> CFRetained<CFDictionary<CFString, CFType>> {
    let name = CFString::from_static_str(NAME);
    let item: [(&CFString, &CFType); 2] = unsafe { [(kSecClass, kSecClassGenericPassword), (kSecAttrService, &name)] };
    let (keys, values): (Vec<_>, Vec<_>) = item.iter().chain(more).copied().unzip();
    CFDictionary::from_slices(&keys, &values)
}

fn error(status: i32) -> Error {
    let why = unsafe { SecCopyErrorMessageString(status, null_mut()) };
    Error::other(why.map_or(format!("the keychain answered {status}"), |why| why.to_string()))
}

/// None when there is none yet.
pub fn load() -> Result<Option<Secret>, Error> {
    let wants_data = item(&[(unsafe { kSecReturnData }, CFBoolean::new(true))]);
    let mut found = std::ptr::null();
    let status = unsafe { SecItemCopyMatching(wants_data.as_opaque(), &mut found) };
    if status == errSecItemNotFound {
        return Ok(None);
    }
    if status != errSecSuccess {
        return Err(error(status));
    }
    let found = std::ptr::NonNull::new(found.cast_mut()).expect("it was found");
    // Asked for as data, it is that.
    let bytes = unsafe { CFRetained::<CFData>::from_raw(found.cast()) }.to_vec();
    bytes.as_slice().try_into().map(|key| Some(Secret(key))).map_err(|_| Error::other("the key has the wrong length"))
}

/// Makes a new key. Whatever the old one encrypted can no longer be read.
pub fn create() -> Result<Secret, Error> {
    let secret = Secret::random();
    let bytes = CFData::from_bytes(&secret.0);
    // The login keychain is not copied to the user's other Macs, as the history is not either.
    let mut status = unsafe { SecItemAdd(item(&[(kSecValueData, &bytes)]).as_opaque(), null_mut()) };
    if status == errSecDuplicateItem {
        let query = item(&[]);
        let value: &CFType = &bytes;
        let update = CFDictionary::from_slices(&[unsafe { kSecValueData }], &[value]);
        status = unsafe { SecItemUpdate(query.as_opaque(), update.as_opaque()) };
    }
    if status == errSecSuccess { Ok(secret) } else { Err(error(status)) }
}
