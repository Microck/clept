//! The connection to macOS and to Clept.

use std::cell::RefCell;
use std::ffi::{c_int, c_void};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::ptr::{NonNull, null, null_mut};
use std::time::Duration;

use clept::palette::{Answer, CLEPT, PALETTE, Request, socket};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, ClassType, MainThreadMarker, define_class, msg_send};
use objc2_app_kit::NSApplication;
use objc2_core_foundation::{CFData, CFDictionary, CFRetained, CFString, CFType};
use objc2_foundation::{NSNotFound, NSRange, NSRect, NSString};
use objc2_input_method_kit::{IMKInputController, IMKServer};
use objc2_security::*;

thread_local! {
    /// The connections to text fields, all on the main thread, and the newest last. When a program gets the
    /// keyboard back macOS often makes two, and ends one of them a moment later.
    static ACTIVE: RefCell<Vec<Retained<Controller>>> = const { RefCell::new(Vec::new()) };
}

define_class!(
    /// macOS finds it by its name, which is in Info.plist (scripts/bundle-macos.sh).
    #[unsafe(super(IMKInputController))]
    #[name = "CleptTextCursor"]
    struct Controller;

    impl Controller {
        /// Asking the program anything in here can lock up Chrome and all that is built on it.
        #[unsafe(method(activateServer:))]
        fn activated(&self, _sender: Option<&AnyObject>) {
            ACTIVE.with_borrow_mut(|active| active.push(objc2::Message::retain(self)));
        }

        #[unsafe(method(deactivateServer:))]
        fn deactivated(&self, _sender: Option<&AnyObject>) {
            ACTIVE.with_borrow_mut(|active| active.retain(|other| !std::ptr::eq(&raw const **other, self)));
        }

        /// No keys.
        #[unsafe(method(recognizedEvents:))]
        fn events(&self, _sender: Option<&AnyObject>) -> usize {
            0
        }

        #[unsafe(method(handleEvent:client:))]
        fn handle(&self, _event: Option<&AnyObject>, _sender: Option<&AnyObject>) -> bool {
            false
        }
    }
);

pub fn run() {
    let main = MainThreadMarker::new().expect("main calls this");
    Controller::class();
    let (name, bundle) = (format!("{PALETTE}_Connection"), NSString::from_str(PALETTE));
    let server = unsafe { IMKServer::initWithName_bundleIdentifier(IMKServer::alloc(), Some(&NSString::from_str(&name)), Some(&bundle)) };
    let _server = server.expect("macOS starts this one time only");
    std::thread::spawn(listen);
    NSApplication::sharedApplication(main).run();
}

fn listen() {
    // Of the one before, which has ended.
    std::fs::remove_file(socket()).ok();
    let listener = UnixListener::bind(socket()).expect("the folder is the user's own");
    let clept = is_clept();
    for stream in listener.incoming().flatten() {
        if !belongs_to(&stream, &clept) {
            continue;
        }
        stream.set_read_timeout(Some(Duration::from_secs(1))).ok();
        stream.set_write_timeout(Some(Duration::from_secs(1))).ok();
        if let Ok(request) = Request::receive(&stream) {
            // Clept stops waiting after a while, and then nobody hears it.
            answer(request).send(&stream).ok();
        }
    }
}

/// Input methods may talk to programs only from the main thread.
fn answer(request: Request) -> Answer {
    let mut answer = Answer::No;
    DispatchQueue::main().exec_sync(|| {
        // Not borrowed while a program answers, as macOS may start or end a connection meanwhile.
        let newest = ACTIVE.with_borrow(|active| active.last().cloned());
        answer = newest.and_then(|controller| ask(&controller, request)).unwrap_or(Answer::No);
    });
    answer
}

fn ask(controller: &Controller, request: Request) -> Option<Answer> {
    // What stands for the text field. It is not of a class that objc2 could know the methods of.
    let field: Option<Retained<AnyObject>> = unsafe { msg_send![controller, client] };
    let field = field?;
    let program: Option<Retained<NSString>> = unsafe { msg_send![&field, bundleIdentifier] };
    let has_keyboard = program?.to_string();
    match request {
        Request::Where => {
            let mut line = NSRect::ZERO;
            // Counted from the text cursor, so 0 is where it is.
            let _: Option<Retained<AnyObject>> = unsafe { msg_send![&field, attributesForCharacterIndex: 0usize, lineHeightRectangle: &mut line] };
            let at = [line.origin.x, line.origin.y, line.size.width, line.size.height];
            Some(Answer::Cursor { program: has_keyboard, at })
        }
        Request::Insert { program, text } => {
            if program != has_keyboard {
                return None;
            }
            // In place of what is selected.
            let selected = NSRange::new(NSNotFound as usize, 0);
            let _: () = unsafe { msg_send![&field, insertText: &*NSString::from_str(&text), replacementRange: selected] };
            Some(Answer::Inserted)
        }
    }
}

// ---- who asks ----------------------------------------------------------------------

/// What the signature of the program that asks must have. Any other one could use this to type into
/// programs, for which macOS makes the user give it a permission.
fn is_clept() -> CFRetained<SecRequirement> {
    let mut wanted = format!("identifier \"{CLEPT}\"");
    // Without a developer's signature, as after a build at home, there is only the name to go by.
    if let Some(team) = own_team() {
        wanted += &format!(" and anchor apple generic and certificate leaf[subject.OU] = \"{team}\"");
    }
    let mut requirement = null_mut();
    unsafe { SecRequirement::create_with_string(&CFString::from_str(&wanted), SecCSFlags::empty(), NonNull::from(&mut requirement)) };
    let requirement = NonNull::new(requirement).expect("it is written as macOS wants it");
    unsafe { CFRetained::from_raw(requirement) }
}

/// The developer who signed this program.
fn own_team() -> Option<String> {
    let mut this = null_mut();
    unsafe { SecCode::copy_self(SecCSFlags::empty(), NonNull::from(&mut this)) };
    let this = unsafe { CFRetained::from_raw(NonNull::new(this)?) };
    let mut about: *const CFDictionary = null();
    // Apple lets a SecCode stand in for the SecStaticCode of the same program.
    let code = unsafe { &*std::ptr::from_ref::<SecCode>(&this).cast::<SecStaticCode>() };
    unsafe { SecCode::copy_signing_information(code, SecCSFlags(kSecCSSigningInformation), NonNull::from(&mut about)) };
    let about = unsafe { CFRetained::from_raw(NonNull::new(about.cast_mut())?) };
    let about = unsafe { about.cast_unchecked::<CFString, CFType>() };
    Some(about.get(unsafe { kSecCodeInfoTeamIdentifier })?.downcast_ref::<CFString>()?.to_string())
}

fn belongs_to(stream: &UnixStream, requirement: &SecRequirement) -> bool {
    unsafe extern "C" {
        fn getsockopt(socket: c_int, level: c_int, name: c_int, value: *mut c_void, length: *mut u32) -> c_int;
    }
    const SOL_LOCAL: c_int = 0;
    const LOCAL_PEERTOKEN: c_int = 6;
    // It names the process for good, while the number of a process can go to another one.
    let mut token = [0u8; 32];
    let mut length = token.len() as u32;
    if unsafe { getsockopt(stream.as_raw_fd(), SOL_LOCAL, LOCAL_PEERTOKEN, token.as_mut_ptr().cast(), &mut length) } != 0
        || length as usize != token.len()
    {
        return false;
    }
    let who = CFDictionary::from_slices(&[unsafe { kSecGuestAttributeAudit }], &[&*CFData::from_bytes(&token)]);
    let mut code = null_mut();
    unsafe { SecCode::copy_guest_with_attributes(None, Some(who.as_opaque()), SecCSFlags::empty(), NonNull::from(&mut code)) };
    let Some(code) = NonNull::new(code) else { return false };
    unsafe { CFRetained::from_raw(code).check_validity(SecCSFlags::empty(), Some(requirement)) == errSecSuccess }
}
