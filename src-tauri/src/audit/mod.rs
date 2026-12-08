use serde::Serialize;
use sqlx::SqlitePool;

use crate::core::AppResult;

#[derive(Debug, Clone, Copy)]
pub enum Actor {
    User,
    System,
}

impl Actor {
    fn as_str(self) -> &'static str {
        match self {
            Actor::User => "user",
            Actor::System => "system",
        }
    }
}

#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AuditEvent {
    pub id: String,
    pub occurred_at: String,
    pub actor: String,
    pub action: String,
    pub target: Option<String>,
    pub detail: Option<String>,
    pub correlation_id: Option<String>,
}

/// Append an audit event. Sensitive keys in `detail` are redacted before storage (defense in depth).
pub async fn record(
    pool: &SqlitePool,
    actor: Actor,
    action: &str,
    target: Option<&str>,
    detail: Option<&serde_json::Value>,
) -> AppResult<String> {
    let id = uuid::Uuid::new_v4().to_string();
    let detail = detail.map(|d| {
        let mut d = d.clone();
        crate::security::redact::redact_json(&mut d);
        d.to_string()
    });
    sqlx::query(
        "INSERT INTO audit_events (id, actor, action, target, detail) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(actor.as_str())
    .bind(action)
    .bind(target)
    .bind(detail)
    .execute(pool)
    .await?;
    Ok(id)
}

pub async fn list_recent(pool: &SqlitePool, limit: u32, offset: u32) -> AppResult<Vec<AuditEvent>> {
    let rows = sqlx::query_as::<_, AuditEvent>(
        "SELECT id, occurred_at, actor, action, target, detail, correlation_id
         FROM audit_events ORDER BY occurred_at DESC, rowid DESC LIMIT ? OFFSET ?",
    )
    .bind(i64::from(limit))
    .bind(i64::from(offset))
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn record_and_list() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::database::open(&dir.path().join("a.sqlite"))
            .await
            .unwrap();
        record(&pool, Actor::System, "app.started", None, None)
            .await
            .unwrap();
        record(
            &pool,
            Actor::User,
            "config.updated",
            Some("config"),
            Some(&serde_json::json!({"fields": ["dryRun"]})),
        )
        .await
        .unwrap();
        let rows = list_recent(&pool, 10, 0).await.unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].action, "config.updated");
        assert_eq!(rows[0].actor, "user");
        assert_eq!(
            list_recent(&pool, 1, 1).await.unwrap()[0].action,
            "app.started"
        );
    }

    #[tokio::test]
    async fn detail_is_redacted() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::database::open(&dir.path().join("a.sqlite"))
            .await
            .unwrap();
        let detail = serde_json::json!({"password": "hunter2", "ok": true});
        record(&pool, Actor::User, "x", None, Some(&detail))
            .await
            .unwrap();
        let rows = list_recent(&pool, 1, 0).await.unwrap();
        let stored = rows[0].detail.as_deref().unwrap();
        assert!(!stored.contains("hunter2"));
        assert!(stored.contains("[REDACTED]"));
    }

    #[tokio::test]
    async fn actor_check_constraint() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::database::open(&dir.path().join("a.sqlite"))
            .await
            .unwrap();
        let r =
            sqlx::query("INSERT INTO audit_events (id, actor, action) VALUES ('x', 'hacker', 'a')")
                .execute(&pool)
                .await;
        assert!(r.is_err());
    }
}
