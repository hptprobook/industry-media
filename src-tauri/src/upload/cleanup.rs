//! Only exact remote receipts authorize removal. A same-size guess never reaches this module.
use sqlx::SqlitePool;

use super::{Approval, ApprovalState, OrderPlan};
use crate::core::AppResult;
use crate::telegram::library::{self, Deleted, Dirs};

pub async fn remember(
    db: &SqlitePool,
    pw: &str,
    order_id: Option<&str>,
    ids: &[String],
    approval: Option<&Approval>,
) -> AppResult<()> {
    if ids.is_empty() && approval.is_none() {
        return Ok(());
    }
    // Recover approval from older versions without making another remote write in a dry run.
    let confirmed = if let Some(a) = approval {
        Some(a.state == ApprovalState::Confirmed)
    } else {
        let proven: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM json_each(?1) wanted WHERE EXISTS
                (SELECT 1 FROM artwork_confirmations a WHERE a.media_id=wanted.value
                 AND a.pw_order_id=?2 AND a.approved_at IS NOT NULL)
             OR EXISTS (SELECT 1 FROM audit_events e,
                json_each(CASE WHEN json_valid(e.detail) THEN e.detail ELSE '{}' END,'$.uploaded') j
                WHERE e.target=?2 AND e.action='industry.upload_finished' AND j.value=wanted.value
                AND json_extract(CASE WHEN json_valid(e.detail) THEN e.detail ELSE '{}' END,
                    '$.approval.state')='confirmed')",
        )
        .bind(serde_json::json!(ids).to_string())
        .bind(pw)
        .fetch_one(db)
        .await?;
        Some(proven as usize == ids.len())
    };
    let mut tx = db.begin().await?;
    sqlx::query(
        "INSERT INTO uploaded_orders(pw_order_id,order_id,approval_confirmed) VALUES(?1,?2,COALESCE(?3,0))
         ON CONFLICT(pw_order_id) DO UPDATE SET
            order_id=COALESCE(excluded.order_id,uploaded_orders.order_id),
            approval_confirmed=COALESCE(?3,uploaded_orders.approval_confirmed)",
    )
    .bind(pw)
    .bind(order_id)
    .bind(confirmed)
    .execute(&mut *tx)
    .await?;
    for id in ids {
        sqlx::query(
            "INSERT INTO uploaded_media(media_id,pw_order_id,approved)
             SELECT id,?2,COALESCE(?3,0) FROM telegram_media WHERE id=?1
             ON CONFLICT(media_id) DO UPDATE SET pw_order_id=excluded.pw_order_id,
                approved=CASE WHEN uploaded_media.pw_order_id=excluded.pw_order_id
                    THEN MAX(uploaded_media.approved,excluded.approved) ELSE excluded.approved END",
        )
        .bind(id)
        .bind(pw)
        .bind(confirmed)
        .execute(&mut *tx)
        .await?;
    }
    if approval.is_some() && confirmed == Some(true) {
        sqlx::query("UPDATE uploaded_media SET approved=1 WHERE pw_order_id=?")
            .bind(pw)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn sweep(db: &SqlitePool, dirs: &Dirs<'_>) -> AppResult<Deleted> {
    // A file reassigned while its upload was in flight must not be removed from its new order.
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT r.media_id FROM uploaded_media r
         JOIN artwork_confirmations a ON a.media_id=r.media_id AND a.pw_order_id=r.pw_order_id
         JOIN telegram_media m ON m.id=r.media_id WHERE m.download_status='completed' AND NOT EXISTS(SELECT 1 FROM supplement_media s WHERE s.media_id=m.id)",
    )
    .fetch_all(db)
    .await?;
    let result = library::delete_uploaded(db, dirs, &ids).await?;
    // If a deletion fails, the active confirmation remains and the next check retries cleanup.
    // Serialize completion with queue replacement so a concurrent sync cannot resurrect the order.
    let mut tx = db.begin().await?;
    sqlx::query(
        "UPDATE uploaded_orders SET finished=CASE WHEN EXISTS
             (SELECT 1 FROM uploaded_media r WHERE r.pw_order_id=uploaded_orders.pw_order_id)
         AND NOT EXISTS (SELECT 1 FROM artwork_confirmations a JOIN telegram_media m ON m.id=a.media_id
             WHERE a.pw_order_id=uploaded_orders.pw_order_id AND m.download_status='completed')
         THEN 1 ELSE 0 END",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM artwork_orders WHERE pw_order_id IN
            (SELECT pw_order_id FROM uploaded_orders WHERE finished=1)",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if result.failed > 0 {
        tracing::warn!(
            failed = result.failed,
            "uploaded media cleanup will retry on next check"
        );
    }
    Ok(result)
}

pub async fn pending(db: &SqlitePool, pw: &str) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM uploaded_orders WHERE pw_order_id=? AND approval_confirmed=0)",
    )
    .bind(pw)
    .fetch_one(db)
    .await?)
}

pub async fn add_approval_retries(db: &SqlitePool, orders: &mut Vec<OrderPlan>) -> AppResult<()> {
    let rows: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT pw_order_id,order_id FROM uploaded_orders WHERE finished=1 AND approval_confirmed=0",
    ).fetch_all(db).await?;
    for (pw, order_id) in rows {
        if orders
            .iter()
            .any(|o| o.pw_order_id.as_deref() == Some(pw.as_str()))
        {
            continue;
        }
        orders.push(OrderPlan {
            key: pw.clone(),
            pw_order_id: Some(pw),
            order_id,
            status: None,
            existing: None,
            problem: None,
            files: Vec::new(),
            target: None,
            qc_error: false,
            to_remove: 0,
            remove: Vec::new(),
            retained: Vec::new(),
            min_images: 1,
            stale: Vec::new(),
        });
    }
    Ok(())
}
