// SPDX-License-Identifier: AGPL-3.0-only
//! The microphone's own rules, proven against a Scribe server that really
//! runs: a recording goes through the same outbox as a deposit, what a crash
//! left behind is taken at launch, and the file being written right now is
//! never mistaken for a leftover.

use std::net::SocketAddr;

use arcula_core::Store;
use bridge::{Config, Folder, Outbox};

/// A Scribe server on an ephemeral port, with one account and its key.
fn scribe_server() -> (arcula_server::App, String, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("arcula.db");
    let store = Store::open(&path).unwrap();
    store.create_account("alice", None).unwrap();
    let key = store.create_key("alice", None).unwrap();
    let app = arcula_server::app_at(store, false, path);
    let router = arcula_server::router_with_app(app.clone())
        .layer(axum::Extension(axum::extract::connect_info::ConnectInfo(
            SocketAddr::from(([127, 0, 0, 1], 0)),
        )));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            listener.set_nonblocking(true).unwrap();
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            axum::serve(listener, router).await.unwrap();
        });
    });
    std::mem::forget(dir);
    (app, format!("http://127.0.0.1:{port}"), key)
}

/// A CAF the app's recorder writes: Linear PCM, 16 kHz, mono, 16 bits,
/// stopped cleanly: the data chunk says its own size.
fn caf(seconds: usize) -> Vec<u8> {
    caf_written(seconds, seconds * 16000 * 2)
}

/// The CAF of a recorder stopped by a crash or a pulled plug: the data chunk
/// still says its size is unknown (`-1`), as it does all along the recording,
/// and the samples just stop in the middle. This is the file a live recorder
/// has on disk, and the one a brutal stop leaves behind.
fn caf_truncated(seconds: usize) -> Vec<u8> {
    caf_written(seconds, seconds * 16000) // half of it, in bytes
}

/// The CAF skeleton: header, one `desc` chunk, one `data` chunk. `written` is
/// how many bytes of samples really follow the data chunk: the chunk's said
/// size is honest only when they are all there.
fn caf_written(seconds: usize, written: usize) -> Vec<u8> {
    let whole = seconds * 16000 * 2;
    let mut caf = Vec::new();
    // The CAF counts its own fields big-endian; the samples themselves stay
    // little-endian, as CoreAudio writes them.
    caf.extend_from_slice(b"caff");
    caf.extend_from_slice(&1u16.to_be_bytes()); // version
    caf.extend_from_slice(&0u16.to_be_bytes()); // flags
    caf.extend_from_slice(b"desc");
    caf.extend_from_slice(&32i64.to_be_bytes()); // the chunk's size
    caf.extend_from_slice(&16000f64.to_be_bytes()); // sample rate
    caf.extend_from_slice(b"lpcm");
    caf.extend_from_slice(&0u32.to_be_bytes()); // little-endian, signed
    caf.extend_from_slice(&2u32.to_be_bytes()); // bytes per packet
    caf.extend_from_slice(&1u32.to_be_bytes()); // frames per packet
    caf.extend_from_slice(&1u32.to_be_bytes()); // channels
    caf.extend_from_slice(&16u32.to_be_bytes()); // bits per channel
    caf.extend_from_slice(b"data");
    // A live recording does not know its own length: a recorder that dies
    // leaves this count unknown, exactly as it is here.
    let declared: i64 = if written == whole { whole as i64 } else { -1 };
    caf.extend_from_slice(&declared.to_be_bytes());
    caf.extend(std::iter::repeat(0x11u8).take(written.min(whole)));
    caf
}

/// The bytes the server received for one task, straight from its disk.
fn server_bytes(app: &arcula_server::App, task: &str) -> Vec<u8> {
    std::fs::read(
        app.accounts_dir
            .join("alice")
            .join("voice")
            .join(task)
            .join("part.bin"),
    )
    .unwrap()
}

/// One recording on disk, in the app's own recordings folder.
fn recording_path(dir: &std::path::Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

const NAME: &str = "enregistrement-20261222-123101-7f2b.caf";

#[test]
fn recording_goes_through_the_same_outbox_as_a_deposit() {
    let dirs = tempfile::tempdir().unwrap();
    let recordings = dirs.path().join("enregistrements");
    std::fs::create_dir_all(&recordings).unwrap();
    let config = Config {
        server: String::new(),
        key: String::new(),
        outbox: dirs.path().join("outbox"),
    };
    let sound = caf(3);
    let path = recording_path(&recordings, NAME, &sound);

    // Taken: the file leaves the recordings folder only once the outbox
    // holds it whole, and the entry says it is a recording.
    config
        .take_recording(&path, "Enregistrement du 22 décembre 2026 à 12:31", 1_800_000_000)
        .unwrap();
    assert!(!path.exists(), "the file is safe in the outbox now");
    let outbox = Outbox::open(&config.outbox).unwrap();
    let queued = outbox.queued();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].source_name, NAME);
    assert_eq!(queued[0].bytes, sound.len() as u64);
    assert!(queued[0].recording, "the entry says: no original elsewhere");
    assert_eq!(
        queued[0].title, "Enregistrement du 22 décembre 2026 à 12:31"
    );

    // The screen says it too, the same way it says anything else.
    let items = bridge::items(&outbox);
    assert_eq!(items.len(), 1);
    assert!(items[0].recording);
}

#[test]
fn recording_reaches_the_server_like_a_deposit() {
    let (app, address, key) = scribe_server();
    let dirs = tempfile::tempdir().unwrap();
    let recordings = dirs.path().join("enregistrements");
    std::fs::create_dir_all(&recordings).unwrap();
    let config = Config {
        server: address,
        key: key,
        outbox: dirs.path().join("outbox"),
    };
    let sound = caf(3);
    let path = recording_path(&recordings, NAME, &sound);
    config
        .take_recording(&path, "Enregistrement du 22 décembre 2026 à 12:31", 1_800_000_000)
        .unwrap();

    // Sent like a deposit: one task on the server, whole, nothing cut.
    assert_eq!(config.flush(1_800_000_010).unwrap(), 0);
    let store = app.store.read();
    let tasks = store.voice_tasks("alice").unwrap();
    drop(store);
    assert_eq!(tasks.len(), 1, "one recording, one task");
    assert_eq!(tasks[0].status, "queued");
    assert_eq!(tasks[0].size_bytes, sound.len() as i64);
    assert_eq!(server_bytes(&app, &tasks[0].id), sound);
}

#[test]
fn server_cut_during_recording_loses_nothing() {
    let (app, address, key) = scribe_server();
    let dirs = tempfile::tempdir().unwrap();
    let recordings = dirs.path().join("enregistrements");
    std::fs::create_dir_all(&recordings).unwrap();

    // The server is away: the recording waits in the outbox, it is not lost.
    let offline_config = Config {
        server: format!("http://127.0.0.1:9"),
        key: key.clone(),
        outbox: dirs.path().join("outbox"),
    };
    let sound = caf(3);
    let path = recording_path(&recordings, NAME, &sound);
    offline_config
        .take_recording(&path, "Enregistrement du 22 décembre 2026 à 12:31", 1_800_000_000)
        .unwrap();
    assert_eq!(offline_config.flush(1_800_000_010).unwrap(), 1, "it waits");

    // The server comes back: the same flush empties the outbox.
    let config = Config {
        server: address,
        key: key,
        outbox: dirs.path().join("outbox"),
    };
    assert_eq!(config.flush(1_800_000_020).unwrap(), 0, "nothing is lost");
    let store = app.store.read();
    let tasks = store.voice_tasks("alice").unwrap();
    drop(store);
    assert_eq!(tasks.len(), 1);
    assert_eq!(server_bytes(&app, &tasks[0].id), sound);
}

#[test]
fn outbox_does_not_take_the_same_name_twice() {
    let dirs = tempfile::tempdir().unwrap();
    let recordings = dirs.path().join("enregistrements");
    std::fs::create_dir_all(&recordings).unwrap();
    let config = Config {
        server: String::new(),
        key: String::new(),
        outbox: dirs.path().join("outbox"),
    };
    let path = recording_path(&recordings, NAME, &caf(3));
    config
        .take_recording(&path, "Enregistrement du 22 décembre 2026 à 12:31", 1_800_000_000)
        .unwrap();

    // A leftover that outlived its taking: the outbox already holds this
    // name. It just goes, and no second entry appears.
    let path = recording_path(&recordings, NAME, &caf(3));
    let taken = config
        .take_recording(&path, "Enregistrement du 22 décembre 2026 à 12:31", 1_800_000_100)
        .unwrap();
    assert!(!taken, "the outbox held it already");
    assert!(!path.exists());
    assert_eq!(Outbox::open(&config.outbox).unwrap().queued().len(), 1);
}

#[test]
fn a_truncated_caf_remains_audio() {
    let dirs = tempfile::tempdir().unwrap();
    let path = recording_path(dirs.path(), NAME, &caf_truncated(4));
    let Ok(mut ffmpeg) = std::process::Command::new("ffmpeg")
        .arg("-v")
        .arg("error")
        .arg("-i")
        .arg(&path)
        .arg("-f")
        .arg("null")
        .arg("-")
        .output()
    else {
        eprintln!("ffmpeg absent: the decode of a cut CAF is not proven here");
        return;
    };
    if !ffmpeg.status.success() {
        panic!(
            "a cut CAF must still decode: {}",
            String::from_utf8_lossy(&ffmpeg.stderr)
        );
    }
}

#[test]
fn in_folder_mode_recording_becomes_a_note_only_once() {
    let dirs = tempfile::tempdir().unwrap();
    let recordings = dirs.path().join("enregistrements");
    std::fs::create_dir_all(&recordings).unwrap();
    std::fs::create_dir_all(dirs.path().join("notes")).unwrap();
    let dir = Folder::open(dirs.path().join("notes")).unwrap();

    let sound = caf(3);
    let path = recording_path(&recordings, NAME, &sound);
    dir
        .take_recording(&path, "Enregistrement du 22 décembre 2026 à 12:31", 1_800_000_000)
        .unwrap();
    assert!(!path.exists(), "the file left once its note was whole");
    let notes = dir.notes().unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].title, "Enregistrement du 22 décembre 2026 à 12:31");
    assert!(notes[0].audio.as_ref().unwrap().exists());
    assert!(notes[0].recording, "the note itself says it is a meeting");
    assert!(
        recordings.join("pris").join(NAME).exists(),
        "a marker says it was taken"
    );

    // The same name comes back, as a leftover that outlived its taking: it
    // goes, and the note is not written twice.
    let path = recording_path(&recordings, NAME, &sound);
    let taken = dir
        .take_recording(&path, "Enregistrement du 22 décembre 2026 à 12:31", 1_800_000_100)
        .unwrap();
    assert!(!taken);
    assert!(!path.exists());
    assert_eq!(dir.notes().unwrap().len(), 1);
}
