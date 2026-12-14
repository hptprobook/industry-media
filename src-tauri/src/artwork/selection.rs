//! Artwork-set capacity only; packaging and append-only supplements are independent.
use crate::core::{AppError, AppResult};
use sqlx::{Sqlite, Transaction};
use std::collections::HashSet;

pub const MAX_IMAGES: usize = 5;
pub const MAX_VIDEOS: usize = 2;
#[derive(Clone, Copy, Debug, Default)]
pub struct Slots {
    pub images: usize,
    pub videos: usize,
}
impl Slots {
    pub fn add(&mut self, mime: &str) -> bool {
        if mime.starts_with("image/") && self.images < MAX_IMAGES {
            self.images += 1;
            true
        } else if mime.starts_with("video/") && self.videos < MAX_VIDEOS {
            self.videos += 1;
            true
        } else {
            false
        }
    }
}
pub fn problem() -> AppError {
    AppError::Validation(
        "Bộ artwork mỗi đơn tối đa 5 ảnh và 2 video; bỏ gán media sai trước khi chọn thêm".into(),
    )
}
/// Serialize every assignment mutation before reading capacities (SQLite writer lock).
pub async fn lock(tx: &mut Transaction<'_, Sqlite>) -> AppResult<()> {
    sqlx::query("UPDATE artwork_confirmations SET assignment_points=assignment_points WHERE 0")
        .execute(&mut **tx)
        .await?;
    Ok(())
}
/// Explicit choices take precedence over unsent automatic choices. Never evict manual/uploaded files.
/// Call in the same transaction as writing the choices, or the reservation is not atomic.
pub async fn reserve_manual(
    tx: &mut Transaction<'_, Sqlite>,
    code: &str,
    ids: &[String],
) -> AppResult<()> {
    lock(tx).await?;
    let selected: HashSet<_> = ids.iter().collect();
    let rows:Vec<(String,String)>=sqlx::query_as("SELECT id,mime_type FROM telegram_media WHERE id IN (SELECT value FROM json_each(?)) AND download_status='completed'")
        .bind(serde_json::json!(ids).to_string()).fetch_all(&mut **tx).await?;
    if rows.len() != selected.len() {
        return Err(AppError::Validation("Có media không còn trên máy".into()));
    }
    let key: String = sqlx::query_scalar(
        "SELECT COALESCE(pw_order_id,sub_barcode) FROM artwork_orders WHERE sub_barcode=?",
    )
    .bind(code)
    .fetch_optional(&mut **tx)
    .await?
    .unwrap_or_else(|| code.to_owned());
    let occupied:Vec<(String,String,bool)>=sqlx::query_as(
        "SELECT a.media_id,m.mime_type,(a.assignment_source='automatic' AND a.approved_at IS NULL AND NOT EXISTS(SELECT 1 FROM uploaded_media u WHERE u.media_id=a.media_id)) AS replaceable
         FROM artwork_confirmations a JOIN telegram_media m ON m.id=a.media_id
         WHERE COALESCE(a.pw_order_id,a.sub_barcode)=? AND a.sub_barcode IS NOT NULL
         ORDER BY replaceable,(a.assignment_text>0) DESC,a.assignment_points DESC,CASE WHEN a.assignment_points=0 THEN a.assignment_text ELSE 0 END DESC,a.media_id")
        .bind(key).fetch_all(&mut **tx).await?;
    let mut slots = Slots::default();
    for (id, mime, replaceable) in &occupied {
        if !replaceable && !selected.contains(id) && !slots.add(mime) {
            return Err(problem());
        }
    }
    for (_, mime) in rows {
        if !slots.add(&mime) {
            return Err(problem());
        }
    }
    for (id, mime, replaceable) in occupied {
        if replaceable && !selected.contains(&id) && !slots.add(&mime) {
            sqlx::query("DELETE FROM artwork_confirmations WHERE media_id=? AND assignment_source='automatic'")
                .bind(&id).execute(&mut **tx).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::artwork::store;
    #[tokio::test]
    async fn manual_quota_is_atomic_shared_by_subitems_and_overrides_only_automatic_files() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::database::open(&dir.path().join("test.sqlite"))
            .await
            .unwrap();
        let orders: Vec<_> = ["A", "B"]
            .into_iter()
            .map(|s| store::NewOrder {
                sub_barcode: s.into(),
                pw_order_id: Some("PW".into()),
                order_name: None,
                product_type: None,
                sku: None,
                refs: vec![],
            })
            .collect();
        store::replace_orders(&db, &orders).await.unwrap();
        sqlx::query(
            "INSERT INTO telegram_chats(account_id,chat_id,kind,title) VALUES(1,2,'group','Media')",
        )
        .execute(&db)
        .await
        .unwrap();
        for i in 0..11 {
            sqlx::query("INSERT INTO telegram_media(id,account_id,chat_id,message_id,message_date,media_type,mime_type,download_status) VALUES(?,1,2,?,'2026-12-09','photo',?,'completed')")
                .bind(format!("m{i}")).bind(i).bind(if i>=8 {"video/mp4"}else{"image/jpeg"}).execute(&db).await.unwrap();
        }
        for i in 0..5 {
            store::confirm(&db, &format!("m{i}"), "A", 1, None)
                .await
                .unwrap();
        }
        assert!(store::confirm(&db, "m5", "B", 1, None).await.is_err());
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM artwork_confirmations")
                .fetch_one(&db)
                .await
                .unwrap(),
            5
        );
        // Manual confirmation of the same existing file does not consume another slot.
        store::confirm(&db, "m0", "B", 1, None).await.unwrap();
        sqlx::query("UPDATE artwork_confirmations SET assignment_source='automatic',assignment_points=12 WHERE media_id='m4'").execute(&db).await.unwrap();
        store::confirm(&db, "m5", "B", 1, None).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM artwork_confirmations WHERE media_id='m4'"
            )
            .fetch_one(&db)
            .await
            .unwrap(),
            0
        );
        store::confirm(&db, "m8", "A", 1, None).await.unwrap();
        store::confirm(&db, "m9", "A", 1, None).await.unwrap();
        assert!(store::confirm(&db, "m10", "B", 1, None).await.is_err());
        // Explicit bulk choices must fail together; no partial assignment or manual eviction.
        assert!(
            store::confirm_all(&db, "A", &[("m6", 1, None), ("m10", 2, None)])
                .await
                .is_err()
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM artwork_confirmations")
                .fetch_one(&db)
                .await
                .unwrap(),
            7
        );
    }
    #[tokio::test]
    async fn migration_recovers_only_audited_automatic_assignments() {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        for migration in crate::database::MIGRATOR
            .iter()
            .filter(|m| m.version < 20261209000020)
        {
            sqlx::raw_sql(migration.sql.clone())
                .execute(&db)
                .await
                .unwrap();
        }
        sqlx::query(
            "INSERT INTO telegram_chats(account_id,chat_id,kind,title) VALUES(1,2,'group','Media')",
        )
        .execute(&db)
        .await
        .unwrap();
        for (i, id) in ["auto", "manual", "unknown"].iter().enumerate() {
            sqlx::query("INSERT INTO telegram_media(id,account_id,chat_id,message_id,message_date,media_type,mime_type,download_status) VALUES(?,1,2,?,'2026-12-09','photo','image/jpeg','completed')")
                .bind(id).bind(i as i64).execute(&db).await.unwrap();
            sqlx::query("INSERT INTO artwork_confirmations(media_id,sub_barcode,pw_order_id,model_version,confirmed_at) VALUES(?,'A','PW','old',?)")
                .bind(id).bind(if *id=="manual" {"2026-12-09T00:00:02.000Z"}else{"2026-12-09T00:00:00.000Z"}).execute(&db).await.unwrap();
            if *id != "unknown" {
                sqlx::query("INSERT INTO audit_events(id,actor,action,target,detail,occurred_at) VALUES(?,'system','automation.assigned',?,?, '2026-12-09T00:00:01.000Z')")
                    .bind(id).bind(id).bind(r#"{"sub_barcode":"A","pw_order_id":"PW"}"#).execute(&db).await.unwrap();
            }
        }
        sqlx::raw_sql(include_str!(
            "../../migrations/20261209000020_artwork_assignment_selection.sql"
        ))
        .execute(&db)
        .await
        .unwrap();
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT media_id,assignment_source FROM artwork_confirmations ORDER BY media_id",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(
            rows,
            vec![
                ("auto".into(), "automatic".into()),
                ("manual".into(), "manual".into()),
                ("unknown".into(), "manual".into())
            ]
        );
    }
}
