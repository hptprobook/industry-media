//! Local copies use the existing media store, previews, albums and recognition pipeline.
//! Account/chat zero is a local source: Telegram user IDs are positive. It is never monitored.
use crate::core::{AppError, AppResult};
use serde::Serialize;
use sqlx::SqlitePool;
use std::path::Path;
use tokio::io::AsyncWriteExt;

pub const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub media_id: String,
}

pub async fn image(
    db: &SqlitePool,
    directory: &Path,
    name: &str,
    bytes: Vec<u8>,
) -> AppResult<Imported> {
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return Err(AppError::Validation(
            "Ảnh phải có dung lượng từ 1 byte đến 20 MB".into(),
        ));
    }
    if name.is_empty() || name.len() > 1024 || name.chars().any(char::is_control) {
        return Err(AppError::Validation("Tên ảnh không hợp lệ".into()));
    }
    let size = bytes.len() as i64;
    let (bytes, mime, extension) = tokio::task::spawn_blocking(move || {
        let (mime, extension) = match image::guess_format(&bytes) {
            Ok(image::ImageFormat::Jpeg) => ("image/jpeg", "jpg"),
            Ok(image::ImageFormat::Png) => ("image/png", "png"),
            Ok(image::ImageFormat::WebP) => ("image/webp", "webp"),
            Ok(image::ImageFormat::Tiff) => ("image/tiff", "tiff"),
            _ => {
                return Err(AppError::Validation(
                    "Chỉ hỗ trợ ảnh JPEG, PNG, WebP và TIFF".into(),
                ))
            }
        };
        if crate::artwork::frames::decode(&bytes).is_none() {
            return Err(AppError::Validation(
                "Ảnh bị lỗi hoặc có kích thước vượt giới hạn đọc".into(),
            ));
        }
        Ok((bytes, mime, extension))
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))??;
    let id = format!("local-{}", uuid::Uuid::new_v4());
    // Only app-generated names are ever joined to the media directory.
    let relative = format!("local/{id}.{extension}");
    let path = crate::storage::safe_join(directory, &relative)?;
    tokio::fs::create_dir_all(path.parent().unwrap()).await?;
    let temporary = path.with_extension("part");
    let write: AppResult<()> = async {
        let mut file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .await?;
        file.write_all(&bytes).await?;
        file.sync_all().await?;
        drop(file);
        tokio::fs::rename(&temporary, &path).await?;
        Ok(())
    }
    .await;
    if let Err(e) = write {
        let _ = tokio::fs::remove_file(&temporary).await;
        return Err(e);
    }
    let save: AppResult<()> = async {
        let mut tx = db.begin().await?;
        sqlx::query("INSERT OR IGNORE INTO telegram_chats(account_id,chat_id,kind,title,monitored,workflow) VALUES(0,0,'group','Ảnh từ máy',0,'media')")
            .execute(&mut *tx).await?;
        sqlx::query("INSERT INTO telegram_media(id,account_id,chat_id,message_id,message_date,caption,media_type,mime_type,file_size,local_file_path,download_status)
            VALUES(?1,0,0,(SELECT COALESCE(MAX(message_id),0)+1 FROM telegram_media WHERE account_id=0 AND chat_id=0),strftime('%Y-%m-%dT%H:%M:%fZ','now'),?2,'photo',?3,?4,?5,'completed')")
            .bind(&id).bind(name).bind(mime).bind(size).bind(&relative).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }.await;
    if let Err(e) = save {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(e);
    }
    Ok(Imported { media_id: id })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn png() -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(8, 8)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    #[tokio::test]
    async fn imported_copy_works_without_telegram_and_uses_existing_library_and_albums() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::database::open(&dir.path().join("db.sqlite"))
            .await
            .unwrap();
        let original = dir.path().join("Ảnh gốc.png");
        let bytes = png();
        tokio::fs::write(&original, &bytes).await.unwrap();
        let media = dir.path().join("media");
        let first = image(&db, &media, "Ảnh gốc.png", bytes.clone())
            .await
            .unwrap();
        let second = image(&db, &media, "second.png", bytes.clone())
            .await
            .unwrap();
        assert_ne!(first.media_id, second.media_id);
        let listed = super::super::list(&db, "image", 24, 0).await.unwrap();
        assert_eq!(listed.total, 2);
        assert_eq!(listed.items[0].chat_title, "Ảnh từ máy");
        let (relative, mime) = super::super::file_of(&db, &first.media_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(tokio::fs::read(media.join(&relative)).await.unwrap(), bytes);
        assert_eq!(crate::albums::list(&db, 10, 0).await.unwrap().1, 2);
        let watched: i64 = sqlx::query_scalar(
            "SELECT monitored FROM telegram_chats WHERE account_id=0 AND chat_id=0",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(watched, 0);
        let thumbnail = |_: &str| dir.path().join("missing.jpg");
        let result = super::super::delete(
            &db,
            &super::super::Dirs {
                media: &media,
                thumbnail: &thumbnail,
            },
            &[first.media_id],
        )
        .await
        .unwrap();
        assert_eq!(result.deleted, 1);
        assert!(!media.join(relative).exists());
        assert_eq!(tokio::fs::read(original).await.unwrap(), bytes);
    }

    #[tokio::test]
    async fn invalid_bytes_and_oversize_files_never_enter_the_library() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::database::open(&dir.path().join("db.sqlite"))
            .await
            .unwrap();
        for bytes in [
            Vec::new(),
            b"not an image".to_vec(),
            vec![0xff, 0xd8, 0xff],
            vec![0; MAX_IMAGE_BYTES + 1],
        ] {
            assert!(image(&db, dir.path(), "image.png", bytes).await.is_err());
        }
        assert_eq!(
            super::super::list(&db, "all", 24, 0).await.unwrap().total,
            0
        );
    }

    #[tokio::test]
    async fn failed_database_save_removes_the_copied_file() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::database::open(&dir.path().join("db.sqlite"))
            .await
            .unwrap();
        sqlx::query("CREATE TRIGGER reject_local BEFORE INSERT ON telegram_media BEGIN SELECT RAISE(ABORT,'test failure'); END").execute(&db).await.unwrap();
        assert!(image(&db, dir.path(), "image.png", png()).await.is_err());
        let mut files = tokio::fs::read_dir(dir.path().join("local")).await.unwrap();
        assert!(files.next_entry().await.unwrap().is_none());
    }
}
