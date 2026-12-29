// SPDX-License-Identifier: AGPL-3.0-only
//! The C edge the Swift app calls. Swift only wraps: everything that decides
//! or computes is in the Rust core (`crates/bridge`). The key travels by
//! argument, from the Keychain, and is never stored here.
//!
//! Every entry point is wrapped: a panic in the core is an error code, never
//! a crash of the app that called it.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use bridge::connection;
use serde_json::json;

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Reads a C string; `None` on a null pointer, so a missing setting never
/// crashes the app.
fn c_text(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .ok()
        .map(|s| s.to_string())
}

/// Keeps an audio file in the outbox, whatever the server's state is.
/// 0 when it is safe, 1 when the file is empty (it is not an audio), 2 on
/// any other failure, 3 on a panic in the core. The file is written whole
/// before this answers.
#[no_mangle]
pub extern "C" fn scribe_keep_audio(
    outbox: *const c_char,
    path: *const c_char,
    title: *const c_char,
) -> c_int {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let (Some(outbox), Some(path), Some(title)) = (c_text(outbox), c_text(path), c_text(title))
        else {
            return 2;
        };
        let config = bridge::Config {
            server: String::new(),
            key: String::new(),
            outbox: PathBuf::from(outbox),
        };
        match config.keep_audio(PathBuf::from(path).as_path(), &title, now()) {
            Ok(_) => 0,
            Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => 1,
            Err(_) => 2,
        }
    }));
    outcome.unwrap_or(3)
}

/// Takes a finished recording: same outbox as [`scribe_keep_audio`], and the
/// file leaves the recordings folder only once the outbox holds it whole.
/// The entry is marked as a recording: it has no original elsewhere.
/// 0 when it is safe, taken now or already held, 1 when the file is empty
/// (it is not an audio), 2 on any other failure, 3 on a panic.
#[no_mangle]
pub extern "C" fn scribe_take_recording(
    outbox: *const c_char,
    path: *const c_char,
    title: *const c_char,
) -> c_int {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let (Some(outbox), Some(path), Some(title)) = (c_text(outbox), c_text(path), c_text(title))
        else {
            return 2;
        };
        let config = bridge::Config {
            server: String::new(),
            key: String::new(),
            outbox: PathBuf::from(outbox),
        };
        match config.take_recording(PathBuf::from(path).as_path(), &title, now()) {
            Ok(_) => 0,
            Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => 1,
            Err(_) => 2,
        }
    }));
    outcome.unwrap_or(3)
}

/// Tries to send everything that waits, once, in one flush at a time.
/// Returns what still waits, the refused items included; never a negative
/// count: -1 on an error, -2 on a panic in the core. "Everything went" is
/// what it never says while anything remains.
#[no_mangle]
pub extern "C" fn scribe_flush(
    outbox: *const c_char,
    server: *const c_char,
    key: *const c_char,
) -> i64 {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let (Some(outbox), Some(server), Some(key)) = (c_text(outbox), c_text(server), c_text(key))
        else {
            return -1;
        };
        let config = bridge::Config {
            server,
            key,
            outbox: PathBuf::from(outbox),
        };
        config.flush(now()).map(|rest| rest as i64).unwrap_or(-1)
    }));
    outcome.unwrap_or(-2)
}

/// Asks the server what became of the audios it took. Returns how many it
/// still works on, to ask again later; -1 on an error, -2 on a panic.
#[no_mangle]
pub extern "C" fn scribe_follow(
    outbox: *const c_char,
    server: *const c_char,
    key: *const c_char,
) -> i64 {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let (Some(outbox), Some(server), Some(key)) = (c_text(outbox), c_text(server), c_text(key))
        else {
            return -1;
        };
        let config = bridge::Config {
            server,
            key,
            outbox: PathBuf::from(outbox),
        };
        config.follow().map(|n| n as i64).unwrap_or(-1)
    }));
    outcome.unwrap_or(-2)
}

/// What the outbox holds, newest first, as a JSON array ([`bridge::Item`]).
/// Null when it cannot be read. The text goes back to [`scribe_text_free`].
#[no_mangle]
pub extern "C" fn scribe_outbox_items(outbox: *const c_char) -> *mut c_char {
    hand_over(|| {
        let outbox = bridge::Outbox::open(PathBuf::from(c_text(outbox)?)).ok()?;
        serde_json::to_string(&bridge::items(&outbox)).ok()
    })
}

/// Takes one item off the outbox. 0 when it is gone, 1 otherwise.
#[no_mangle]
pub extern "C" fn scribe_outbox_remove(outbox: *const c_char, id: *const c_char) -> c_int {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let (Some(outbox), Some(id)) = (c_text(outbox), c_text(id)) else {
            return 1;
        };
        bridge::Outbox::open(PathBuf::from(outbox))
            .and_then(|o| o.remove(&id))
            .map_or(1, |()| 0)
    }));
    outcome.unwrap_or(1)
}

/// Opens a sign-in by the browser: `{"url", "pending"}`, or `{"error"}` in
/// one word ([`bridge::connection::Failure::code`]). `pending` goes back
/// whole to [`scribe_sign_in_finish`]; it holds a secret of this sign-in and
/// stays in memory.
#[no_mangle]
pub extern "C" fn scribe_sign_in_start(
    server: *const c_char,
    redirect: *const c_char,
) -> *mut c_char {
    hand_over(|| {
        let outcome = connection::start(&c_text(server)?, &c_text(redirect)?);
        Some(match outcome {
            Ok(pending) => json!({ "url": pending.url, "pending": json!(pending).to_string() }),
            Err(failure) => json!({ "error": failure.code() }),
        }
        .to_string())
    })
}

/// Ends it with the address the browser came back to: `{"access"}`, to keep
/// in the Keychain, or `{"error"}`.
#[no_mangle]
pub extern "C" fn scribe_sign_in_finish(
    pending: *const c_char,
    callback: *const c_char,
) -> *mut c_char {
    hand_over(|| {
        let pending: connection::Pending = serde_json::from_str(&c_text(pending)?).ok()?;
        Some(answer(connection::finish(&pending, &c_text(callback)?, now()).map(Some)))
    })
}

/// The other way in, with a key: `{"access"}` once the server says it may
/// deposit, or `{"error"}`.
#[no_mangle]
pub extern "C" fn scribe_key_access(server: *const c_char, key: *const c_char) -> *mut c_char {
    hand_over(|| Some(answer(connection::with_key(&c_text(server)?, &c_text(key)?).map(Some))))
}

/// A fresh access when the one given is about to end, or whatever its age
/// with `force`: `{"access"}` to keep in place of the old one at once, `{}`
/// when the old one still does, or `{"error"}`.
#[no_mangle]
pub extern "C" fn scribe_access_renew(access: *const c_char, force: c_int) -> *mut c_char {
    hand_over(|| {
        let access: connection::Access = serde_json::from_str(&c_text(access)?).ok()?;
        Some(answer(connection::renew(&access, force != 0, now())))
    })
}

/// The same access at the service's present address, to keep in place of the
/// old one: `{"access"}`, or `{}` when it did not move.
#[no_mangle]
pub extern "C" fn scribe_access_moved(access: *const c_char) -> *mut c_char {
    hand_over(|| {
        let access: connection::Access = serde_json::from_str(&c_text(access)?).ok()?;
        Some(answer(Ok(connection::moved(&access))))
    })
}

/// Whose access it is, asked to the server: `{"account"}` or `{"error"}`.
#[no_mangle]
pub extern "C" fn scribe_account(access: *const c_char) -> *mut c_char {
    hand_over(|| {
        let access: connection::Access = serde_json::from_str(&c_text(access)?).ok()?;
        Some(match connection::account(&access) {
            Ok(account) => json!({ "account": account }),
            Err(failure) => json!({ "error": failure.code() }),
        }
        .to_string())
    })
}

/// Ends the access on the server too, when it answers. It goes to the
/// network; whatever comes back, the person is out.
#[no_mangle]
pub extern "C" fn scribe_sign_out(access: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(access) = c_text(access).and_then(|a| serde_json::from_str(&a).ok()) {
            connection::revoke(&access);
        }
    }));
}

/// The outbox after the server is left: only what waits, whole. 0 when done.
#[no_mangle]
pub extern "C" fn scribe_outbox_leave(outbox: *const c_char) -> c_int {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let Some(outbox) = c_text(outbox) else {
            return 1;
        };
        bridge::Outbox::open(PathBuf::from(outbox))
            .and_then(|o| o.leave())
            .map_or(1, |()| 0)
    }));
    outcome.unwrap_or(1)
}

/// `access` travels as a text of its own: Swift keeps it whole, without
/// having to know what is in it.
fn answer(outcome: Result<Option<connection::Access>, connection::Failure>) -> String {
    match outcome {
        Ok(Some(access)) => json!({ "access": json!(access).to_string() }),
        Ok(None) => json!({}),
        Err(failure) => json!({ "error": failure.code() }),
    }
    .to_string()
}

/// Hands a text over, or null; a panic is null too.
fn hand_over(run: impl FnOnce() -> Option<String>) -> *mut c_char {
    catch_unwind(AssertUnwindSafe(run))
        .ok()
        .flatten()
        .and_then(|text| CString::new(text).ok())
        .map_or(std::ptr::null_mut(), CString::into_raw)
}

/// Writes an audio and its note in the person's own folder, without a server.
/// 0 when both are there, 1 when the file is empty (it is not an audio), 2 on
/// any other failure, 3 on a panic in the core, 4 when the folder is not
/// there, 5 when it cannot be written to. Nothing is left behind by a
/// failure, and nothing that was there is written over.
#[no_mangle]
pub extern "C" fn scribe_folder_keep(
    folder: *const c_char,
    path: *const c_char,
    title: *const c_char,
) -> c_int {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let (Some(folder), Some(path), Some(title)) = (c_text(folder), c_text(path), c_text(title))
        else {
            return 2;
        };
        let kept = bridge::Folder::open(folder)
            .and_then(|f| f.keep_audio(PathBuf::from(path).as_path(), &title, now()));
        match kept {
            Ok(_) => 0,
            Err(bridge::FolderError::Empty) => 1,
            Err(bridge::FolderError::Missing) => 4,
            Err(bridge::FolderError::ReadOnly) => 5,
            Err(_) => 2,
        }
    }));
    outcome.unwrap_or(3)
}

/// Takes a finished recording into the folder, like [`scribe_folder_keep`]:
/// the file leaves the recordings folder only once its note is whole. `at`
/// is when it began, in Unix time; zero or less is now.
/// 0 when it is safe, taken now or already kept, 1 when the file is empty,
/// 2 on any other failure, 3 on a panic, 4 when the folder is not there,
/// 5 when it refuses to be written to.
#[no_mangle]
pub extern "C" fn scribe_take_recording_to_folder(
    folder: *const c_char,
    path: *const c_char,
    title: *const c_char,
    at: i64,
) -> c_int {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let (Some(folder), Some(path), Some(title)) = (c_text(folder), c_text(path), c_text(title))
        else {
            return 2;
        };
        let taken = bridge::Folder::open(folder)
            .and_then(|f| f.take_recording(PathBuf::from(path).as_path(), &title, if at > 0 { at } else { now() }));
        match taken {
            Ok(_) => 0,
            Err(bridge::FolderError::Empty) => 1,
            Err(bridge::FolderError::Missing) => 4,
            Err(bridge::FolderError::ReadOnly) => 5,
            Err(_) => 2,
        }
    }));
    outcome.unwrap_or(3)
}

/// The folder's notes, newest first, as a JSON array of `title`, `created_at`
/// (Unix time), `path` and `audio` (absent audio: null). Null when the folder
/// cannot be read. The caller gives the text back to [`scribe_text_free`].
#[no_mangle]
pub extern "C" fn scribe_folder_notes(folder: *const c_char) -> *mut c_char {
    hand_over(|| {
        let notes = bridge::Folder::open(c_text(folder)?).ok()?.notes().ok()?;
        serde_json::to_string(&notes).ok()
    })
}

/// Writes into a note of the folder what [`scribe_transcribe`] heard in its
/// audio. The audio goes, unless `keep_audio` or unless nobody speaks in it;
/// `nothing` is then what the note says. 0 when it is written, 2 on any other
/// failure, 3 on a panic, 4 when the note or the folder is not there, 5 when
/// it refuses to be written to.
#[no_mangle]
pub extern "C" fn scribe_folder_write_text(
    folder: *const c_char,
    note: *const c_char,
    heard: *const c_char,
    keep_audio: bool,
    nothing: *const c_char,
) -> c_int {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let (Some(folder), Some(note), Some(heard), Some(nothing)) =
            (c_text(folder), c_text(note), c_text(heard), c_text(nothing))
        else {
            return 2;
        };
        let Ok(heard) = serde_json::from_str::<bridge::Heard>(&heard) else {
            return 2;
        };
        let written = bridge::Folder::open(folder)
            .and_then(|f| f.write_text(PathBuf::from(note).as_path(), &heard, keep_audio, &nothing));
        match written {
            Ok(()) => 0,
            Err(bridge::FolderError::Missing) => 4,
            Err(bridge::FolderError::ReadOnly) => 5,
            Err(_) => 2,
        }
    }));
    outcome.unwrap_or(3)
}

/// Reads an audio on this machine: `pcm` is 16 kHz, mono, 32-bit float,
/// little-endian, no header; `model` a Whisper model. Long: never on the main
/// thread. `progress` is told the percent done, from the calling thread. Gives
/// `{"seconds":…,"segments":[{"start":…,"end":…,"text":…}]}`, or null when the
/// audio or the model cannot be read.
#[cfg(feature = "speech")]
#[no_mangle]
pub extern "C" fn scribe_transcribe(
    model: *const c_char,
    pcm: *const c_char,
    threads: u32,
    progress: Option<extern "C" fn(c_int)>,
) -> *mut c_char {
    hand_over(|| {
        let heard = bridge::speech::transcribe(
            PathBuf::from(c_text(model)?).as_path(),
            PathBuf::from(c_text(pcm)?).as_path(),
            threads,
            move |percent| {
                if let Some(progress) = progress {
                    progress(percent);
                }
            },
        )
        .map_err(|e| eprintln!("speech: {e}"))
        .ok()?;
        serde_json::to_string(&heard).ok()
    })
}

/// Frees a text this library handed out; null is fine.
///
/// # Safety
/// `text` comes from this library and is freed once.
#[no_mangle]
pub unsafe extern "C" fn scribe_text_free(text: *mut c_char) {
    if !text.is_null() {
        drop(unsafe { CString::from_raw(text) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_codes_scribe_keep_audio_answers() {
        let dirs = tempfile::tempdir().unwrap();
        let outbox = CString::new(dirs.path().join("outbox").to_str().unwrap()).unwrap();
        let title = CString::new("Dictee").unwrap();
        // An empty file is its own answer: it is not an audio.
        let empty = dirs.path().join("vide.wav");
        std::fs::write(&empty, b"").unwrap();
        let path = CString::new(empty.to_str().unwrap()).unwrap();
        assert_eq!(
            scribe_keep_audio(outbox.as_ptr(), path.as_ptr(), title.as_ptr()),
            1,
            "an empty file has its own code"
        );
        // A file that cannot be read is another failure, with its own code.
        let absent = CString::new(dirs.path().join("absent.wav").to_str().unwrap()).unwrap();
        assert_eq!(
            scribe_keep_audio(outbox.as_ptr(), absent.as_ptr(), title.as_ptr()),
            2,
            "an unreadable file is not the empty-file answer"
        );
        // A missing title is a failure too, not a crash.
        assert_eq!(
            scribe_keep_audio(outbox.as_ptr(), path.as_ptr(), std::ptr::null()),
            2
        );
    }

    #[test]
    fn the_codes_scribe_flush_answers() {
        let outbox = CString::new("/nowhere/at/all").unwrap();
        let server = CString::new("https://scribe.example.net").unwrap();
        let key = CString::new("k").unwrap();
        assert_eq!(
            scribe_flush(outbox.as_ptr(), server.as_ptr(), key.as_ptr()),
            -1,
            "a broken outbox is -1, never a count"
        );
        assert_eq!(
            scribe_flush(std::ptr::null(), server.as_ptr(), key.as_ptr()),
            -1
        );
    }

    fn read_json(text: *mut c_char) -> serde_json::Value {
        assert!(!text.is_null());
        let parsed = serde_json::from_str(unsafe { CStr::from_ptr(text) }.to_str().unwrap()).unwrap();
        unsafe { scribe_text_free(text) };
        parsed
    }

    #[test]
    fn what_the_outbox_shows_and_lets_go() {
        let dirs = tempfile::tempdir().unwrap();
        let c = |t: &str| CString::new(t).unwrap();
        let outbox = c(dirs.path().join("outbox").to_str().unwrap());
        let audio = dirs.path().join("a.wav");
        std::fs::write(&audio, b"audio").unwrap();
        let (path, title) = (c(audio.to_str().unwrap()), c("Dictée"));
        assert_eq!(scribe_keep_audio(outbox.as_ptr(), path.as_ptr(), title.as_ptr()), 0);
        let items = read_json(scribe_outbox_items(outbox.as_ptr()));
        assert_eq!(items[0]["title"], "Dictée");
        assert_eq!(items[0]["state"], "waiting");
        // Only an item of the outbox can be removed.
        let elsewhere = c("../../a");
        assert_eq!(scribe_outbox_remove(outbox.as_ptr(), elsewhere.as_ptr()), 1);
        assert!(audio.exists());
        let id = c(items[0]["id"].as_str().unwrap());
        assert_eq!(scribe_outbox_remove(outbox.as_ptr(), id.as_ptr()), 0);
        assert_eq!(read_json(scribe_outbox_items(outbox.as_ptr())), json!([]));
        assert!(audio.exists(), "the person's own file is never touched");
        assert!(scribe_outbox_items(std::ptr::null()).is_null());
    }

    #[test]
    fn the_answers_of_a_sign_in() {
        let c = |t: &str| CString::new(t).unwrap();
        let (loin, key) = (c("http://scribe.example.net"), c("k"));
        let error = json!({ "error": "address" });
        assert_eq!(read_json(scribe_sign_in_start(loin.as_ptr(), key.as_ptr())), error);
        assert_eq!(read_json(scribe_key_access(loin.as_ptr(), key.as_ptr())), error);
        assert!(scribe_sign_in_finish(key.as_ptr(), key.as_ptr()).is_null());
        // A key does not end on its own, and a refused one is over.
        let answer = c(r#"{"server":"https://scribe.example.net","bearer":"k"}"#);
        assert_eq!(read_json(scribe_access_renew(answer.as_ptr(), 0)), json!({}));
        assert_eq!(read_json(scribe_access_renew(answer.as_ptr(), 1)), json!({ "error": "ended" }));
        assert!(scribe_access_renew(key.as_ptr(), 0).is_null());
        assert_eq!(read_json(scribe_access_moved(answer.as_ptr())), json!({}));
        let old = c(r#"{"server":"https://arcula.loculus.dev","bearer":"k"}"#);
        let fresh = read_json(scribe_access_moved(old.as_ptr()));
        assert!(fresh["access"].as_str().unwrap().contains("https://scribe.loculus.dev"));
        let silent = c(r#"{"server":"http://127.0.0.1:1","bearer":"k"}"#);
        assert_eq!(read_json(scribe_account(silent.as_ptr())), json!({ "error": "unreachable" }));
        assert!(scribe_account(key.as_ptr()).is_null());
        scribe_sign_out(std::ptr::null());
        assert_eq!(scribe_outbox_leave(std::ptr::null()), 1);
    }

    #[test]
    fn the_codes_scribe_folder_keep_answers() {
        let dirs = tempfile::tempdir().unwrap();
        let c = |p: PathBuf| CString::new(p.to_str().unwrap()).unwrap();
        let root = c(dirs.path().to_path_buf());
        let title = CString::new("Dictée").unwrap();
        std::fs::write(dirs.path().join("a.wav"), b"audio").unwrap();
        std::fs::write(dirs.path().join("vide.wav"), b"").unwrap();
        let keep = |root: &CString, name: &str| {
            let path = c(dirs.path().join(name));
            scribe_folder_keep(root.as_ptr(), path.as_ptr(), title.as_ptr())
        };
        assert_eq!(keep(&root, "a.wav"), 0);
        assert_eq!(keep(&root, "vide.wav"), 1);
        assert_eq!(keep(&root, "absent.wav"), 2);
        assert_eq!(keep(&c(dirs.path().join("ailleurs")), "a.wav"), 4);
        assert_eq!(
            scribe_folder_keep(std::ptr::null(), title.as_ptr(), title.as_ptr()),
            2
        );

        let text = scribe_folder_notes(root.as_ptr());
        assert!(!text.is_null());
        let parsed: serde_json::Value =
            serde_json::from_str(unsafe { CStr::from_ptr(text) }.to_str().unwrap()).unwrap();
        unsafe { scribe_text_free(text) };
        assert_eq!(parsed.as_array().unwrap().len(), 1);
        assert_eq!(parsed[0]["title"], "Dictée");
        assert!(parsed[0]["created_at"].as_i64().unwrap() > 0);
        assert!(parsed[0]["path"].as_str().unwrap().ends_with("Dictée.md"));
        assert!(parsed[0]["audio"].as_str().unwrap().ends_with("Dictée.wav"));

        assert!(scribe_folder_notes(c(dirs.path().join("ailleurs")).as_ptr()).is_null());
        assert!(scribe_folder_notes(std::ptr::null()).is_null());
        unsafe { scribe_text_free(std::ptr::null_mut()) };
    }

    #[test]
    fn the_codes_scribe_take_recording_answers() {
        let dirs = tempfile::tempdir().unwrap();
        let c = |p: std::path::PathBuf| CString::new(p.to_str().unwrap()).unwrap();
        let outbox = c(dirs.path().join("outbox"));
        let title = CString::new("Dictée").unwrap();
        std::fs::create_dir_all(dirs.path().join("enregistrements")).unwrap();
        // Taken: same code as a keep, and the file leaves.
        std::fs::write(dirs.path().join("enregistrements/a.caf"), b"audio").unwrap();
        let path = c(dirs.path().join("enregistrements/a.caf"));
        assert_eq!(
            scribe_take_recording(outbox.as_ptr(), path.as_ptr(), title.as_ptr()),
            0
        );
        assert!(!dirs.path().join("enregistrements/a.caf").exists());
        // The screen sees it as a recording: no original elsewhere.
        let items = read_json(scribe_outbox_items(outbox.as_ptr()));
        assert_eq!(items[0]["recording"], true);
        // An empty file is its own answer.
        std::fs::write(dirs.path().join("enregistrements/vide.caf"), b"").unwrap();
        let empty = c(dirs.path().join("enregistrements/vide.caf"));
        assert_eq!(
            scribe_take_recording(outbox.as_ptr(), empty.as_ptr(), title.as_ptr()),
            1
        );
        assert_eq!(
            scribe_take_recording(outbox.as_ptr(), c(dirs.path().join("absent")).as_ptr(), title.as_ptr()),
            2
        );
    }

    #[test]
    fn the_codes_scribe_take_recording_to_folder_answers() {
        let dirs = tempfile::tempdir().unwrap();
        let c = |p: std::path::PathBuf| CString::new(p.to_str().unwrap()).unwrap();
        let notes = dirs.path().join("notes");
        std::fs::create_dir_all(&notes).unwrap();
        let folder = c(notes.clone());
        let title = CString::new("Dictée").unwrap();
        let dir = dirs.path().join("enregistrements");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.caf"), b"audio").unwrap();
        let path = c(dir.join("a.caf"));
        assert_eq!(
            scribe_take_recording_to_folder(folder.as_ptr(), path.as_ptr(), title.as_ptr(), 0),
            0
        );
        assert!(!dir.join("a.caf").exists());
        assert_eq!(dir.join("pris").join("a.caf").exists(), true);
        // The same name comes back: it was kept already, no second note.
        std::fs::write(dir.join("a.caf"), b"audio").unwrap();
        assert_eq!(
            scribe_take_recording_to_folder(folder.as_ptr(), path.as_ptr(), title.as_ptr(), 0),
            0
        );
        let parsed = read_json(scribe_folder_notes(folder.as_ptr()));
        assert_eq!(parsed.as_array().unwrap().len(), 1, "one recording, one note");
        // The folder away and the empty file keep their own codes.
        std::fs::write(dir.join("vide.caf"), b"").unwrap();
        let empty = c(dir.join("vide.caf"));
        assert_eq!(
            scribe_take_recording_to_folder(folder.as_ptr(), empty.as_ptr(), title.as_ptr(), 0),
            1
        );
        assert_eq!(
            scribe_take_recording_to_folder(
                c(dirs.path().join("ailleurs")).as_ptr(),
                path.as_ptr(),
                title.as_ptr(),
                0,
            ),
            4
        );
    }
}
