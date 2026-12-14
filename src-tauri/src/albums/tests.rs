use sqlx::SqlitePool;

use super::{assign, list, unassign};
use crate::artwork::store::{self, NewOrder};

async fn media(db: &SqlitePool, id: &str, message: i64, group: Option<i64>, status: &str) {
    sqlx::query(
        "INSERT INTO telegram_media (id, account_id, chat_id, message_id, grouped_id, message_date,
           media_type, mime_type, local_file_path, download_status)
         VALUES (?1, 1, 2, ?2, ?3, printf('2026-12-08T00:00:%02dZ', ?2), 'photo', 'image/jpeg',
                 ?1, ?4)",
    )
    .bind(id)
    .bind(message)
    .bind(group)
    .bind(status)
    .execute(db)
    .await
    .unwrap();
}

#[tokio::test]
async fn albums_follow_telegram_and_orders_are_given_per_file() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("t.sqlite"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO telegram_chats (account_id, chat_id, kind, title) VALUES (1, 2, 'group', 'Media')")
        .execute(&db)
        .await
        .unwrap();
    let order = |code: &str| NewOrder {
        sub_barcode: code.into(),
        pw_order_id: Some(format!("PW-{code}")),
        order_name: None,
        product_type: None,
        sku: None,
        refs: Vec::new(),
    };
    store::replace_orders(&db, &[order("A"), order("B")])
        .await
        .unwrap();
    // Out of order, with a skipped member and a late one still downloading.
    media(&db, "b", 2, Some(900), "completed").await;
    media(&db, "a", 1, Some(900), "completed").await;
    media(&db, "late", 3, Some(900), "pending").await;
    media(&db, "liked", 4, Some(900), "skipped").await;
    // Sent right after, but not in the album.
    media(&db, "alone", 5, None, "completed").await;
    media(&db, "next", 6, None, "completed").await;

    let (albums, total) = list(&db, 10, 0).await.unwrap();
    assert_eq!(total, 3);
    let ids = |i: usize| -> Vec<&str> {
        let files = albums[i].files.iter();
        files.map(|f| f.media_id.as_str()).collect()
    };
    assert_eq!(
        (ids(0), ids(1), ids(2)),
        (vec!["next"], vec!["alone"], vec!["a", "b"])
    );
    assert_eq!((albums[2].downloading, albums[2].failed), (1, 0));
    assert_eq!(list(&db, 2, 2).await.unwrap().0.len(), 1);

    // Nothing spreads to the rest of the album, and two orders in one album are fine.
    assign(&db, "A", &["a".into()]).await.unwrap();
    let album = list(&db, 10, 0).await.unwrap().0.remove(2);
    assert!(album.files[0].assigned.is_some() && album.files[1].assigned.is_none());
    assign(&db, "B", &["b".into()]).await.unwrap();
    assign(&db, "B", &["a".into()]).await.unwrap();
    // The order id stays after the order has left the queue.
    store::replace_orders(&db, &[order("A")]).await.unwrap();
    let album = list(&db, 10, 0).await.unwrap().0.remove(2);
    let given = album.files[0].assigned.as_ref().unwrap();
    assert_eq!(given.pw_order_id.as_deref(), Some("PW-B"));
    let retained = crate::artwork::matching::Matching::load(&db).await.unwrap();
    let b = retained
        .orders
        .iter()
        .find(|o| o.order.sub_barcode == "B")
        .unwrap();
    assert!(
        b.order.pinned,
        "retained assignments cannot enter the automatic queue"
    );
    assert_eq!(
        retained.ranked(b).len(),
        2,
        "chosen files remain visible before text/features exist"
    );

    // All or nothing.
    assert!(assign(&db, "A", &["alone".into(), "late".into()])
        .await
        .is_err());
    assert!(assign(&db, "gone", &["alone".into()]).await.is_err());
    unassign(&db, &["a".into(), "b".into()]).await.unwrap();
    let (albums, _) = list(&db, 10, 0).await.unwrap();
    assert!(albums
        .iter()
        .flat_map(|a| &a.files)
        .all(|f| f.assigned.is_none()));
}

#[tokio::test]
async fn empty_sessions_are_hidden_before_counting_and_pagination() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::database::open(&dir.path().join("t.sqlite"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO telegram_chats (account_id, chat_id, kind, title) VALUES (1, 2, 'group', 'Media')")
        .execute(&db).await.unwrap();
    media(&db, "visible", 1, Some(100), "completed").await;
    media(&db, "mixed-error", 2, Some(100), "failed").await;
    media(&db, "second", 3, None, "completed").await;
    media(&db, "empty-error", 4, Some(200), "failed").await;
    media(&db, "empty-pending", 5, Some(200), "pending").await;
    media(&db, "empty-alone", 6, None, "failed").await;
    let (page, total) = list(&db, 1, 0).await.unwrap();
    assert_eq!(total, 2);
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].files[0].media_id, "second");
    let (page, total) = list(&db, 1, 1).await.unwrap();
    assert_eq!(total, 2);
    assert_eq!(page[0].files[0].media_id, "visible");
    assert_eq!(page[0].failed, 1);
    assert!(list(&db, 1, 2).await.unwrap().0.is_empty());
    sqlx::query(
        "UPDATE telegram_media SET download_status='skipped' WHERE download_status='completed'",
    )
    .execute(&db)
    .await
    .unwrap();
    let (page, total) = list(&db, 10, 0).await.unwrap();
    assert_eq!(total, 0);
    assert!(page.is_empty());
}
