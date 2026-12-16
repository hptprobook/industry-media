//! Why a file was or was not given to an order, in the user's words, from what the AI saved.

use std::collections::HashMap;

use sqlx::SqlitePool;

use super::matching::{same_lettering, AUTO_CONFIDENCE};
use super::{ai, personalization, store};
use crate::core::AppResult;

/// Lines to show under each of these files.
pub async fn explain(
    db: &SqlitePool,
    media_ids: &[&str],
) -> AppResult<HashMap<String, Vec<String>>> {
    let mut found = HashMap::new();
    if media_ids.is_empty() {
        return Ok(found);
    }
    let model: Option<String> = sqlx::query_scalar("SELECT model FROM ai_state WHERE id = 1")
        .fetch_optional(db)
        .await?
        .flatten();
    let Some(model) = model else {
        for id in media_ids {
            found.insert(
                (*id).to_string(),
                vec!["AI đang tắt: file này không được kiểm tra.".to_string()],
            );
        }
        return Ok(found);
    };
    let references = store::references(db).await?;
    let reads = ai::reads(db, &model).await?;
    for id in media_ids {
        let assigned: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT assignment_source, pw_order_id FROM artwork_confirmations WHERE media_id = ?",
        )
        .bind(id)
        .fetch_optional(db)
        .await?;
        // Newest last: its reason is the latest answer about this file.
        let pairs: Vec<(String, bool, f32, String)> = sqlx::query_as(
            "SELECT sha256, matched, confidence, reason FROM ai_pairs
             WHERE media_id = ? AND model = ? ORDER BY rowid",
        )
        .bind(id)
        .bind(&model)
        .fetch_all(db)
        .await?;
        let rejected: Vec<String> =
            sqlx::query_scalar("SELECT sub_barcode FROM artwork_rejections WHERE media_id = ?")
                .bind(id)
                .fetch_all(db)
                .await?;

        let mut lines = Vec::new();
        let reading = reads.get(&ai::media_key(id)).map(|r| ai::lettering_of(r));
        match reading.map(str::trim) {
            Some("") => lines.push("AI đọc: sản phẩm không có chữ.".to_string()),
            Some(text) => lines.push(format!("AI đọc trên sản phẩm: “{text}”.")),
            None => {}
        }
        if let Some((source, _)) = &assigned {
            lines.push(if source == "automatic" {
                "Được gán tự động.".to_string()
            } else {
                "Do bạn chọn.".to_string()
            });
        }

        let compared = references
            .iter()
            .filter(|r| pairs.iter().any(|p| p.0 == r.sha256))
            .count();
        let best = pairs
            .iter()
            .filter(|p| p.1)
            .max_by(|a, b| a.2.total_cmp(&b.2));
        if pairs.is_empty() {
            lines.push(
                "AI chưa so file này với artwork nào: đang chờ đủ lượt hỏi (bấm kiểm tra ngay), \
                 hoặc không đọc được file."
                    .to_string(),
            );
        } else if let Some((sha, _, confidence, reason)) = best {
            let reference = references.iter().find(|r| &r.sha256 == sha);
            let codes: Vec<&str> = reference
                .iter()
                .flat_map(|r| &r.orders)
                .filter_map(|o| o.pw_order_id.as_deref())
                .collect();
            let codes = if codes.is_empty() {
                "không còn trong hàng chờ".to_string()
            } else {
                codes.join(", ")
            };
            lines.push(format!(
                "AI khớp đơn {codes} ({:.0}%): {reason}",
                confidence * 100.0
            ));
            if assigned.is_none() {
                let artwork = reads.get(&ai::art_key(sha)).map(|r| ai::lettering_of(r));
                let refused = reference
                    .is_some_and(|r| r.orders.iter().all(|o| rejected.contains(&o.sub_barcode)));
                lines.push(match (artwork, reading) {
                    _ if refused => "Chưa gán: bạn đã bỏ file này khỏi đơn đó.".to_string(),
                    (Some(a), Some(p))
                        if !same_lettering(a, p)
                            && personalization::one_letter_off(a, p).is_none() =>
                    {
                        format!("Chưa gán: chữ khác artwork “{a}”.")
                    }
                    _ if *confidence < AUTO_CONFIDENCE => {
                        "Chưa gán: độ chắc chắn dưới 90%, cần bạn chọn.".to_string()
                    }
                    (None, _) | (_, None) => {
                        "Chưa gán: chưa đọc đủ chữ hai bên để tự gán.".to_string()
                    }
                    _ => "Chưa gán: chờ bạn chọn hoặc lượt tự gán tiếp theo.".to_string(),
                });
            }
        } else if let Some((.., reason)) = pairs.last() {
            lines.push(format!(
                "AI không thấy mẫu nào khớp trong {compared} artwork đã so: {reason}"
            ));
        }
        let skipped = references.len().saturating_sub(compared);
        if assigned.is_none() && !pairs.is_empty() && best.is_none() && skipped > 0 {
            lines.push(format!(
                "Còn {skipped}/{} artwork đang chờ chưa được so (bị lọc bớt theo chữ và từ khoá).",
                references.len()
            ));
        }
        found.insert((*id).to_string(), lines);
    }
    Ok(found)
}
