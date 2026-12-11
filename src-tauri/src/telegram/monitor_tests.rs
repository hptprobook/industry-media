//! Monitor behaviour against the in-memory fake (says nothing about real Telegram).

use std::path::Path;
use std::sync::Arc;

use sqlx::SqlitePool;
use tempfile::TempDir;
use tokio::sync::Notify;

use super::download::{DownloadHandler, QUOTA_REASON};
use super::error::TelegramError;
use super::mock::{chat, jpeg, photo, text, MockTelegram};
use super::monitor::MediaMonitor;
use super::service::{TelegramService, TelegramState};
use super::store;
use crate::jobs::{self, Category, JobEngine};
use crate::security::MemorySecretStore;

const CHAT: i64 = -1_000_000_000_010;
const OTHER: i64 = -1_000_000_000_020;
const ACCOUNT: i64 = 9_007_199_254_740_993;

struct Fixture {
    dir: TempDir,
    db: SqlitePool,
    mock: MockTelegram,
    telegram: Arc<TelegramService>,
    monitor: Arc<MediaMonitor>,
    jobs: Arc<JobEngine>,
}

fn monitor_for(db: &SqlitePool, telegram: &Arc<TelegramService>, dir: &Path) -> Arc<MediaMonitor> {
    Arc::new(MediaMonitor::new(
        db.clone(),
        telegram.clone(),
        dir.join("media"),
        1024,
        Arc::new(Notify::new()),
    ))
}

/// Logged in, with CHAT (5 old messages) and OTHER available.
async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("app.sqlite"))
        .await
        .unwrap();
    let mock = MockTelegram::new("12345", None);
    {
        let mut s = mock.state.lock().unwrap();
        s.chats = vec![chat(CHAT, false), chat(OTHER, false), chat(-77, true)];
        s.messages.insert(CHAT, (1..=5).map(photo).collect());
        s.messages.insert(OTHER, vec![photo(1)]);
    }
    let telegram = Arc::new(TelegramService::new(
        dir.path().join("telegram.session"),
        Arc::new(MemorySecretStore::default()),
        Arc::new(mock.clone()),
    ));
    telegram
        .save_credentials(12345, &"a".repeat(32))
        .await
        .unwrap();
    telegram.request_code("+84901234567").await.unwrap();
    telegram.submit_code("12345").await.unwrap();
    let monitor = monitor_for(&db, &telegram, dir.path());
    let mut jobs = JobEngine::new(db.clone(), Arc::new(Notify::new()));
    jobs.register(Arc::new(DownloadHandler::new(monitor.clone())), 2);
    Fixture {
        jobs: Arc::new(jobs),
        dir,
        db,
        mock,
        telegram,
        monitor,
    }
}

impl Fixture {
    fn post(&self, message: super::backend::RemoteMessage, file: Option<Vec<u8>>) {
        let mut s = self.mock.state.lock().unwrap();
        if let Some(bytes) = file {
            s.files.insert((CHAT, message.message_id), bytes);
        }
        s.messages.get_mut(&CHAT).unwrap().push(message);
    }

    async fn watch(&self) {
        self.monitor.set_monitored(CHAT, true, true).await.unwrap();
    }

    async fn media(&self) -> Vec<store::MediaItem> {
        store::list_media(&self.db, ACCOUNT, None, None, 200, 0)
            .await
            .unwrap()
            .0
    }

    /// Run download jobs until none is due.
    async fn drain(&self) {
        while self.jobs.run_once(Category::Download).await.unwrap() {}
    }

    async fn make_due(&self) {
        sqlx::query("UPDATE jobs SET scheduled_at = 0")
            .execute(&self.db)
            .await
            .unwrap();
        self.monitor.clear_pause();
        self.jobs.wake();
    }

    async fn job(&self) -> jobs::Job {
        jobs::store::list(&self.db, None, None, 1, 0)
            .await
            .unwrap()
            .0
            .remove(0)
    }
}

#[tokio::test]
async fn liked_cleanup_removes_album_and_late_results_cannot_restore_it() {
    use super::{library, liked_cleanup};
    use crate::artwork::{store as artwork, sync};

    let f = fixture().await;
    f.watch().await;
    f.post(photo(6), Some(jpeg()));
    f.post(photo(7), Some(jpeg()));
    let mut standalone = photo(8);
    standalone.grouped_id = None;
    f.post(standalone, Some(jpeg()));
    f.monitor.sync_once(None).await.unwrap();
    f.drain().await;
    let media = f.media().await;
    let album_id = &media.iter().find(|m| m.message_id == 6).unwrap().id;
    let (relative, _) = library::file_of(&f.db, album_id).await.unwrap().unwrap();
    let cache = f.dir.path().join("cache");
    tokio::fs::create_dir_all(&cache).await.unwrap();
    let preview = sync::media_thumb_path(&cache, album_id);
    tokio::fs::write(&preview, b"preview").await.unwrap();
    artwork::save_media_text(&f.db, album_id, Ok("NAME"))
        .await
        .unwrap();
    artwork::save_media(&f.db, album_id, Ok(&[vec![1.0, 0.0]]))
        .await
        .unwrap();
    // A sibling outside the downloaded library carries the album's reaction.
    f.mock
        .state
        .lock()
        .unwrap()
        .messages
        .get_mut(&CHAT)
        .unwrap()
        .iter_mut()
        .find(|m| m.message_id == 5)
        .unwrap()
        .liked = true;
    let result = liked_cleanup::run_once(&f.monitor, &cache).await.unwrap();
    assert_eq!((result.deleted, result.failed), (2, 0));
    assert!(!f.dir.path().join("media").join(relative).exists());
    assert!(!preview.exists());
    assert_eq!(library::list(&f.db, "all", 10, 0).await.unwrap().total, 1);
    // An in-flight OCR/model result or a click on a stale suggestion must not restore derived rows.
    artwork::save_media_text(&f.db, album_id, Ok("late"))
        .await
        .unwrap();
    artwork::save_media(&f.db, album_id, Ok(&[vec![1.0, 0.0]]))
        .await
        .unwrap();
    artwork::confirm(&f.db, album_id, "stale-order", 1, Some(0.9))
        .await
        .unwrap();
    artwork::confirm_all(&f.db, "stale-order", &[(album_id.as_str(), 1, Some(0.9))])
        .await
        .unwrap();
    for table in ["media_texts", "media_embeddings", "artwork_confirmations"] {
        let count: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT COUNT(*) FROM {table} WHERE media_id = ?"
        )))
        .bind(album_id)
        .fetch_one(&f.db)
        .await
        .unwrap();
        assert_eq!(count, 0, "late write to {table}");
    }
    let events = crate::audit::list_recent(&f.db, 10, 0).await.unwrap();
    assert!(events
        .iter()
        .any(|e| e.action == "media.liked_cleanup" && e.actor == "system"));
    f.monitor.sync_history(CHAT, 100).await.unwrap();
    f.monitor.sync_once(None).await.unwrap();
    f.drain().await;
    assert!(library::file_of(&f.db, album_id).await.unwrap().is_none());
}

#[tokio::test]
async fn liked_cleanup_deletes_a_liked_video_but_keeps_unliked_and_missing_messages() {
    use super::{backend::MediaKind, library, liked_cleanup};

    let f = fixture().await;
    f.watch().await;
    let mut video = photo(6);
    video.grouped_id = None;
    let remote = video.media.as_mut().unwrap();
    remote.kind = MediaKind::Video;
    remote.mime_type = "video/mp4".into();
    let mut bytes = b"\0\0\0\x18ftypmp42".to_vec();
    bytes.resize(16, 0);
    f.post(video, Some(bytes));
    for id in [7, 8] {
        let mut message = photo(id);
        message.grouped_id = None;
        f.post(message, Some(jpeg()));
    }
    f.monitor.sync_once(None).await.unwrap();
    f.drain().await;
    {
        let mut state = f.mock.state.lock().unwrap();
        let messages = state.messages.get_mut(&CHAT).unwrap();
        messages
            .iter_mut()
            .find(|m| m.message_id == 6)
            .unwrap()
            .liked = true;
        messages.retain(|m| m.message_id != 8);
    }
    let result = liked_cleanup::run_once(&f.monitor, &f.dir.path().join("cache"))
        .await
        .unwrap();
    assert_eq!(result.deleted, 1);
    assert_eq!(library::list(&f.db, "video", 10, 0).await.unwrap().total, 0);
    assert_eq!(library::list(&f.db, "image", 10, 0).await.unwrap().total, 2);
}

#[tokio::test]
async fn liked_cleanup_keeps_files_on_request_failure_and_ignores_unmonitored_chats() {
    use super::{library, liked_cleanup};

    let f = fixture().await;
    f.watch().await;
    f.post(photo(6), Some(jpeg()));
    f.monitor.sync_once(None).await.unwrap();
    f.drain().await;
    f.mock.state.lock().unwrap().fail_next = Some(TelegramError::FloodWait(30));
    let cache = f.dir.path().join("cache");
    assert_eq!(
        liked_cleanup::run_once(&f.monitor, &cache)
            .await
            .unwrap_err(),
        TelegramError::FloodWait(30)
    );
    assert_eq!(library::list(&f.db, "all", 10, 0).await.unwrap().total, 1);
    f.monitor.set_monitored(CHAT, false, false).await.unwrap();
    {
        let mut state = f.mock.state.lock().unwrap();
        state.read_chats.clear();
        state
            .messages
            .get_mut(&CHAT)
            .unwrap()
            .iter_mut()
            .for_each(|m| m.liked = true);
    }
    assert_eq!(
        liked_cleanup::run_once(&f.monitor, &cache)
            .await
            .unwrap()
            .deleted,
        0
    );
    assert!(f.mock.state.lock().unwrap().read_chats.is_empty());
    assert_eq!(library::list(&f.db, "all", 10, 0).await.unwrap().total, 1);
}

#[tokio::test]
async fn enabling_needs_confirmation_and_an_unprotected_chat() {
    let f = fixture().await;
    assert!(f.monitor.set_monitored(CHAT, true, false).await.is_err());
    assert!(f.monitor.set_monitored(-77, true, true).await.is_err());
    assert!(f.monitor.set_monitored(12_345, true, true).await.is_err());
    f.watch().await;
    let list = f.monitor.list_chats().await.unwrap();
    assert_eq!(list.iter().filter(|c| c.monitored).count(), 1);
    assert_eq!(list[0].chat_id, CHAT.to_string());
}

#[tokio::test]
async fn only_new_messages_of_selected_chats_are_read() {
    let f = fixture().await;
    f.watch().await;
    f.monitor.sync_once(None).await.unwrap();
    assert!(f.media().await.is_empty(), "history is not read by default");

    f.post(text(6), None);
    f.post(photo(7), Some(jpeg()));
    f.monitor.sync_once(None).await.unwrap();
    f.monitor.sync_once(None).await.unwrap();
    f.drain().await;

    let media = f.media().await;
    assert_eq!(media.len(), 1);
    assert_eq!(media[0].download_status, "completed");
    assert_eq!(media[0].grouped_id, Some(9_007_199_254_740_995));
    let path = f
        .dir
        .path()
        .join("media")
        .join(media[0].local_file_path.as_deref().unwrap());
    assert_eq!(std::fs::read(path).unwrap(), jpeg());
    let json = serde_json::to_value(&media[0]).unwrap();
    assert_eq!(json["groupedId"], "9007199254740995");
    assert_eq!(json["chatId"], CHAT.to_string());
    assert!(!f.mock.state.lock().unwrap().read_chats.contains(&OTHER));
}

#[tokio::test]
async fn checkpoint_survives_restart_and_recovers_missed_messages() {
    let f = fixture().await;
    f.watch().await;
    // Posted while the "app" was closed: more than one page.
    for id in 6..=230 {
        f.post(photo(id), None);
    }
    let restarted = monitor_for(&f.db, &f.telegram, f.dir.path());
    restarted.sync_once(None).await.unwrap();
    restarted.sync_once(None).await.unwrap();
    let (_, total) = store::list_media(&f.db, ACCOUNT, None, None, 1, 0)
        .await
        .unwrap();
    assert_eq!(total, 225);
    let chats = store::monitored_chats(&f.db, ACCOUNT).await.unwrap();
    assert_eq!(chats[0].last_message_id, 230);
}

#[tokio::test]
async fn deleting_removes_the_file_and_is_not_downloaded_again() {
    use super::library::{self, Dirs};

    let f = fixture().await;
    f.watch().await;
    f.post(photo(6), Some(jpeg()));
    f.post(photo(7), Some(jpeg()));
    f.monitor.sync_once(None).await.unwrap();
    f.drain().await;

    let page = library::list(&f.db, "image", 10, 0).await.unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(library::list(&f.db, "video", 10, 0).await.unwrap().total, 0);
    let id = page.items[0].id.clone();
    let media = f.dir.path().join("media");
    let (relative, _) = library::file_of(&f.db, &id).await.unwrap().unwrap();
    assert!(media.join(&relative).is_file());

    let thumbnail = |id: &str| f.dir.path().join(format!("{id}.jpg"));
    std::fs::write(thumbnail(&id), b"x").unwrap();
    let dirs = Dirs {
        media: &media,
        thumbnail: &thumbnail,
    };
    let ids = [id.clone(), "unknown".to_string()];
    let result = library::delete(&f.db, &dirs, &ids).await.unwrap();
    assert_eq!((result.deleted, result.failed), (1, 0));
    assert!(!media.join(&relative).exists());
    assert!(!thumbnail(&id).exists());
    assert_eq!(library::ids(&f.db, "all").await.unwrap().len(), 1);
    assert_eq!(f.media().await.len(), 1);
    let counts = store::counts(&f.db, ACCOUNT).await.unwrap();
    assert_eq!((counts.completed, counts.skipped), (1, 0));

    // Reading the same history again does not bring it back.
    f.monitor.sync_history(CHAT, 100).await.unwrap();
    f.monitor.sync_once(None).await.unwrap();
    f.drain().await;
    assert!(!media.join(&relative).exists());
    assert!(library::file_of(&f.db, &id).await.unwrap().is_none());
}

#[tokio::test]
async fn history_is_bounded_and_deduplicated() {
    let f = fixture().await;
    f.watch().await;
    assert!(f.monitor.sync_history(CHAT, 0).await.is_err());
    assert!(f.monitor.sync_history(OTHER, 10).await.is_err());

    f.monitor.sync_history(CHAT, 2).await.unwrap();
    f.monitor.sync_once(None).await.unwrap();
    let ids: Vec<i64> = f.media().await.iter().map(|m| m.message_id).collect();
    assert_eq!(ids, [5, 4]);

    // A second request continues further back and stops at the start of the chat.
    f.monitor.sync_history(CHAT, 100).await.unwrap();
    f.monitor.sync_once(None).await.unwrap();
    assert_eq!(f.media().await.len(), 5);
    let chats = store::monitored_chats(&f.db, ACCOUNT).await.unwrap();
    assert_eq!(chats[0].backfill_remaining, 0);
}

#[tokio::test]
async fn bad_content_is_not_kept_and_protected_media_is_never_downloaded() {
    let f = fixture().await;
    f.watch().await;
    f.post(photo(6), Some(b"MZ this is not a jpeg".to_vec()));
    let mut secret = photo(7);
    secret.media.as_mut().unwrap().protected = true;
    f.post(secret, Some(jpeg()));
    let mut zip = photo(8);
    zip.media.as_mut().unwrap().mime_type = "application/zip".into();
    f.post(zip, Some(jpeg()));
    f.post(photo(9), None); // deleted on Telegram
    f.monitor.sync_once(None).await.unwrap();
    f.drain().await;

    let status: Vec<(i64, String, Option<String>)> = f
        .media()
        .await
        .into_iter()
        .map(|m| (m.message_id, m.download_status, m.error_code))
        .collect();
    assert_eq!(
        status,
        [
            (9, "failed".into(), Some("TG_MEDIA_UNAVAILABLE".into())),
            (7, "skipped".into(), Some("MEDIA_PROTECTED".into())),
            (6, "skipped".into(), Some("MEDIA_SIGNATURE".into())),
        ]
    );
    let chat_dir = f
        .dir
        .path()
        .join("media")
        .join(ACCOUNT.to_string())
        .join(CHAT.to_string());
    assert_eq!(std::fs::read_dir(chat_dir).unwrap().count(), 0);
}

#[tokio::test]
async fn flood_wait_and_network_errors_keep_the_download_pending() {
    let f = fixture().await;
    f.watch().await;
    f.post(photo(6), Some(jpeg()));
    f.monitor.sync_once(None).await.unwrap();

    for (error, attempts) in [
        (TelegramError::FloodWait(30), 0),
        (TelegramError::Network("down".into()), 1),
    ] {
        f.mock.state.lock().unwrap().fail_next = Some(error.clone());
        assert!(f.jobs.run_once(Category::Download).await.unwrap());
        assert_eq!(f.media().await[0].download_status, "pending");
        assert_eq!(f.media().await[0].error_code.as_deref(), Some(error.code()));
        assert_eq!(f.job().await.attempts, attempts);
        assert!(!f.jobs.run_once(Category::Download).await.unwrap());
        f.make_due().await;
    }
    f.drain().await;
    assert_eq!(f.media().await[0].download_status, "completed");
    assert_eq!(f.job().await.state, "completed");
}

#[tokio::test]
async fn interrupted_download_restarts_and_quota_blocks() {
    let f = fixture().await;
    f.watch().await;
    let mut huge = photo(6);
    huge.media.as_mut().unwrap().size = Some(2 * 1024 * 1024 * 1024);
    f.post(huge, Some(jpeg()));
    f.monitor.sync_once(None).await.unwrap();
    f.drain().await;
    assert!(f.monitor.status().quota_exceeded);
    assert_eq!(f.job().await.last_error.as_deref(), Some(QUOTA_REASON));

    // Killed while downloading.
    sqlx::query("UPDATE telegram_media SET download_status = 'downloading'")
        .execute(&f.db)
        .await
        .unwrap();
    sqlx::query("UPDATE jobs SET state = 'running', attempts = 1, lease_until = 0")
        .execute(&f.db)
        .await
        .unwrap();
    f.monitor.prepare().await.unwrap();
    assert_eq!(f.jobs.recover(i64::MAX).await.unwrap(), 1);

    f.monitor.set_quota_mb(10_240);
    f.drain().await;
    assert_eq!(f.media().await[0].download_status, "completed");
}

#[tokio::test]
async fn media_recorded_before_the_queue_gets_jobs() {
    let f = fixture().await;
    f.watch().await;
    f.post(photo(6), Some(jpeg()));
    f.post(photo(7), Some(jpeg()));
    f.monitor.sync_once(None).await.unwrap();
    sqlx::query("DELETE FROM jobs")
        .execute(&f.db)
        .await
        .unwrap();
    sqlx::query("UPDATE telegram_media SET download_status = 'failed' WHERE message_id = 7")
        .execute(&f.db)
        .await
        .unwrap();

    f.monitor.prepare().await.unwrap();
    f.monitor.prepare().await.unwrap();
    f.drain().await;
    let status: Vec<String> = f
        .media()
        .await
        .into_iter()
        .map(|m| m.download_status)
        .collect();
    assert_eq!(status, ["failed", "completed"]);
    assert_eq!(f.jobs.retry_failed(None, None).await.unwrap(), 1);
    f.drain().await;
    assert_eq!(f.media().await[0].download_status, "completed");
}

#[tokio::test]
async fn cancelling_a_download_skips_the_media_until_retried() {
    let f = fixture().await;
    f.watch().await;
    f.post(photo(6), Some(jpeg()));
    f.monitor.sync_once(None).await.unwrap();
    let id = f.job().await.id;

    assert!(f.jobs.cancel(&id).await.unwrap());
    f.drain().await;
    assert_eq!(f.media().await[0].download_status, "skipped");
    assert_eq!(
        f.media().await[0].error_code.as_deref(),
        Some("JOB_CANCELLED")
    );

    assert!(f.jobs.retry(&id).await.unwrap());
    assert_eq!(f.media().await[0].download_status, "pending");
    f.drain().await;
    assert_eq!(f.media().await[0].download_status, "completed");
}

#[tokio::test]
async fn unmonitor_drops_pending_and_stops_reading() {
    let f = fixture().await;
    f.watch().await;
    f.post(photo(6), Some(jpeg()));
    f.monitor.sync_once(None).await.unwrap();
    f.monitor.set_monitored(CHAT, false, false).await.unwrap();
    assert!(f.media().await.is_empty());
    assert!(!f.jobs.run_once(Category::Download).await.unwrap());

    f.post(photo(7), Some(jpeg()));
    f.monitor.sync_once(None).await.unwrap();
    assert!(f.media().await.is_empty());
    // Re-enabling starts from now, not from the old checkpoint.
    f.watch().await;
    f.monitor.sync_once(None).await.unwrap();
    assert!(f.media().await.is_empty());
}

#[tokio::test]
async fn revoked_session_logs_out() {
    let f = fixture().await;
    f.watch().await;
    f.mock.state.lock().unwrap().fail_next = Some(TelegramError::SessionRevoked);
    assert_eq!(
        f.monitor.sync_once(None).await,
        Err(TelegramError::SessionRevoked)
    );
    f.telegram.mark_revoked().await;
    assert_eq!(
        f.telegram.status().await.unwrap().state,
        TelegramState::LoggedOut
    );
}

#[tokio::test]
async fn liked_media_and_its_album_are_not_downloaded() {
    let f = fixture().await;
    f.watch().await;
    let in_album = |id, album| super::backend::RemoteMessage {
        grouped_id: album,
        ..photo(id)
    };
    // Liked before the app read it: the whole album is recorded as skipped.
    f.post(in_album(6, Some(1)), Some(jpeg()));
    f.post(
        super::backend::RemoteMessage {
            liked: true,
            ..in_album(7, Some(1))
        },
        Some(jpeg()),
    );
    // Liked between reading the message and downloading it.
    f.post(in_album(8, Some(2)), Some(jpeg()));
    f.post(in_album(9, Some(2)), Some(jpeg()));
    f.post(in_album(10, None), Some(jpeg()));
    f.monitor.sync_once(None).await.unwrap();
    for m in f
        .mock
        .state
        .lock()
        .unwrap()
        .messages
        .get_mut(&CHAT)
        .unwrap()
    {
        m.liked |= m.message_id == 9;
    }
    f.drain().await;

    for item in f.media().await {
        let expected = if item.message_id == 10 {
            ("completed", None)
        } else {
            ("skipped", Some("MEDIA_LIKED"))
        };
        assert_eq!(
            (item.download_status.as_str(), item.error_code.as_deref()),
            expected,
            "message {}",
            item.message_id
        );
    }
}

#[tokio::test]
async fn an_album_is_liked_only_when_all_of_it_is_approved() {
    use super::{library, like};
    use crate::upload::mark_approved;

    let f = fixture().await;
    f.watch().await;
    // An album of its own: `photo` alone puts every message in the fixture's album.
    for message_id in [6, 7] {
        let post = super::backend::RemoteMessage {
            grouped_id: Some(1),
            ..photo(message_id)
        };
        f.post(post, Some(jpeg()));
    }
    f.monitor.sync_once(None).await.unwrap();
    f.drain().await;
    let media = f.media().await;
    let id = |message| {
        let found = media.iter().find(|m| m.message_id == message).unwrap();
        found.id.clone()
    };
    for message in [6, 7] {
        sqlx::query(
            "INSERT INTO artwork_confirmations (media_id, sub_barcode, model_version, pw_order_id)
             VALUES (?, 'SB', 'test', 'PW1')",
        )
        .bind(id(message))
        .execute(&f.db)
        .await
        .unwrap();
    }
    let liked = || -> Vec<i32> {
        let s = f.mock.state.lock().unwrap();
        let posted = s.messages[&CHAT].iter();
        posted.filter(|m| m.liked).map(|m| m.message_id).collect()
    };

    // Nothing approved: nothing happens.
    let report = like::approved(&f.monitor, "PW1").await.unwrap();
    assert_eq!(report, like::LikeReport::default());
    mark_approved(&f.db, &[id(7)]).await.unwrap();
    let report = like::approved(&f.monitor, "PW1").await.unwrap();
    assert_eq!((report.liked, report.notes.len()), (0, 1));
    assert!(liked().is_empty());

    // The other one is deleted by the user, so the album is done with.
    let cache = f.dir.path().join("cache");
    let thumbnail = |media: &str| cache.join(media);
    let dirs = library::Dirs {
        media: &f.monitor.media_dir,
        thumbnail: &thumbnail,
    };
    library::delete(&f.db, &dirs, &[id(6)]).await.unwrap();

    f.mock.state.lock().unwrap().fail_next = Some(TelegramError::Rejected("no".into()));
    let report = like::approved(&f.monitor, "PW1").await.unwrap();
    assert_eq!((report.liked, report.notes.len()), (0, 1));

    let report = like::approved(&f.monitor, "PW1").await.unwrap();
    assert_eq!((report.liked, report.notes.len()), (1, 0));
    assert_eq!(liked(), [6]);
    // A second time finds the like already there.
    like::approved(&f.monitor, "PW1").await.unwrap();
    assert_eq!(liked(), [6]);
}

#[tokio::test]
async fn a_packaging_album_is_liked_once_all_of_it_is_uploaded() {
    use super::like;

    let f = fixture().await;
    f.watch().await;
    for message_id in [6, 7] {
        let post = super::backend::RemoteMessage {
            grouped_id: Some(1),
            ..photo(message_id)
        };
        f.post(post, Some(jpeg()));
    }
    f.monitor.sync_once(None).await.unwrap();
    f.drain().await;
    let media = f.media().await;
    let id = |message| {
        let found = media.iter().find(|m| m.message_id == message).unwrap();
        found.id.clone()
    };
    let liked = || -> Vec<i32> {
        let s = f.mock.state.lock().unwrap();
        let posted = s.messages[&CHAT].iter();
        posted.filter(|m| m.liked).map(|m| m.message_id).collect()
    };
    let uploaded = |media_id: String| {
        sqlx::query("INSERT INTO packaging_results(media_id,state) VALUES(?,'uploaded')")
            .bind(media_id)
            .execute(&f.db)
    };

    uploaded(id(6)).await.unwrap();
    like::packaged(&f.monitor, &id(6)).await.unwrap();
    assert!(liked().is_empty());

    uploaded(id(7)).await.unwrap();
    let report = like::packaged(&f.monitor, &id(7)).await.unwrap();
    assert_eq!((report.liked, report.notes.len()), (1, 0));
    assert_eq!(liked(), [6]);
}
