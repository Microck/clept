//! The key to the history on disk, in the Secret Service: GNOME Keyring, KWallet or KeePassXC. It
//! encrypts the key with the user's sign-in or a password. Programs that run as the same user can read
//! it while it is open.

use std::collections::HashMap;
use std::io::{Error, ErrorKind};
use std::time::Duration;

use rune_dbus::{Connection, DecodeBody, EncodeBody, MatchRule, ObjectPath, Signature, Value};

use crate::files::Secret;

const SERVICE: &str = "org.freedesktop.secrets";
const PATH: &str = "/org/freedesktop/secrets";
/// What the user reads in Seahorse or KWalletManager.
const LABEL: &str = "Clept history key";
/// How the key is found again. The first says to those programs that the second alone is about it.
const ATTRIBUTES: [(&str, &str); 2] = [("xdg:schema", "org.freedesktop.Secret.Generic"), ("application", crate::ID)];
/// The service may have to be started first.
const REPLY: Duration = Duration::from_secs(25);
/// The user types a password meanwhile.
const ANSWER: Duration = Duration::from_secs(300);

/// None when there is none yet. ErrorKind::Unsupported when there is no Secret Service at all.
pub fn load() -> Result<Option<Secret>, Error> {
    let store = Store::open()?;
    let (open, locked): (Vec<ObjectPath>, Vec<ObjectPath>) = store.call(PATH, "Service", "SearchItems", &(HashMap::from(ATTRIBUTES),))?;
    let Some(item) = open.first().or(locked.first()) else { return Ok(None) };
    if open.is_empty() {
        store.unlock(item)?;
    }
    // The session, its parameters, the key and what kind of bytes it is.
    let ((_, _, key, _),): ((ObjectPath, Vec<u8>, Vec<u8>, String),) = store.call(item.as_str(), "Item", "GetSecret", &(&store.session,))?;
    let key = key.as_slice().try_into().map_err(|_| Error::other("the key has the wrong length"))?;
    Ok(Some(Secret(key)))
}

/// Makes a new key. Whatever the old one encrypted can no longer be read.
pub fn create() -> Result<Secret, Error> {
    let store = Store::open()?;
    let collection = store.default_collection()?;
    let secret = Secret::random();
    let text = Signature::from_static("s");
    let attributes = ATTRIBUTES.map(|(name, value)| (Value::from(name), Value::from(value))).to_vec();
    let properties = HashMap::from([
        ("org.freedesktop.Secret.Item.Label", Value::from(LABEL)),
        ("org.freedesktop.Secret.Item.Attributes", Value::Dict(text.clone(), text, attributes)),
    ]);
    let nothing: &[u8] = &[];
    let value = (&store.session, nothing, &secret.0[..], "application/octet-stream");
    // True replaces the old one.
    let (_, prompt): (ObjectPath, ObjectPath) = store.call(collection.as_str(), "Collection", "CreateItem", &(properties, &value, true))?;
    store.answer(&prompt)?;
    Ok(secret)
}

/// One conversation with the service, which ends with the connection.
struct Store {
    bus: Connection,
    session: ObjectPath,
}

impl Store {
    fn open() -> Result<Store, Error> {
        let none = |why: rune_dbus::Error| Error::new(ErrorKind::Unsupported, format!("There is no keyring for its key: {why}"));
        let bus = Connection::session_timeout(REPLY).map_err(none)?;
        // Plain means that the key crosses the bus as it is, which is the user's own. Whoever can listen
        // there can ask the service as well.
        let (_, session): (Value, ObjectPath) = bus
            .call(Some(SERVICE), PATH, Some("org.freedesktop.Secret.Service"), "OpenSession", &("plain", Value::from("")), REPLY)
            .map_err(|why| if why.is_service_unavailable() { none(why) } else { Error::other(why.to_string()) })?;
        Ok(Store { bus, session })
    }

    fn call<Reply: DecodeBody>(&self, path: &str, interface: &str, method: &str, args: &impl EncodeBody) -> Result<Reply, Error> {
        let interface = format!("org.freedesktop.Secret.{interface}");
        // True overwrites the messages in memory afterwards, as some hold the key.
        let reply = self.bus.call_with_options(Some(SERVICE), path, Some(&interface), method, args, REPLY, None, true);
        reply.map_err(|why| Error::other(why.to_string()))
    }

    /// Where new secrets go. One that has never been used has none yet.
    fn default_collection(&self) -> Result<ObjectPath, Error> {
        let found: ObjectPath = self.call(PATH, "Service", "ReadAlias", &("default",))?;
        if found.as_str() != "/" {
            self.unlock(&found)?;
            return Ok(found);
        }
        let label = HashMap::from([("org.freedesktop.Secret.Collection.Label", Value::from("Login"))]);
        let (made, prompt): (ObjectPath, ObjectPath) = self.call(PATH, "Service", "CreateCollection", &(label, "default"))?;
        match self.answer(&prompt)? {
            Some(Value::ObjectPath(made)) => Ok(made),
            Some(_) => Err(Error::other("the keyring gave no place for the key")),
            None => Ok(made),
        }
    }

    fn unlock(&self, what: &ObjectPath) -> Result<(), Error> {
        let (_, prompt): (Vec<ObjectPath>, ObjectPath) = self.call(PATH, "Service", "Unlock", &(vec![what.clone()],))?;
        self.answer(&prompt).map(drop)
    }

    /// Lets the service ask the user, and waits for what comes of it. None when it had nothing to ask.
    fn answer(&self, prompt: &ObjectPath) -> Result<Option<Value>, Error> {
        if prompt.as_str() == "/" {
            return Ok(None);
        }
        let rule = MatchRule::signal().sender(SERVICE).path(prompt.as_str()).interface("org.freedesktop.Secret.Prompt").member("Completed");
        let answer = self.bus.subscribe(rule, REPLY).map_err(|why| Error::other(why.to_string()))?;
        // The empty text is the window the question belongs to: none.
        self.call::<()>(prompt.as_str(), "Prompt", "Prompt", &("",))?;
        let answer = self.bus.wait_signal(answer, Some(ANSWER), None).and_then(|answer| answer.decode_body::<(bool, Value)>());
        match answer {
            Ok((false, result)) => Ok(Some(result.into_unwrapped())),
            _ => Err(Error::other("the keyring stayed locked")),
        }
    }
}
