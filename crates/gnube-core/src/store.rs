//! What Gnube remembers: subscriptions and downloaded videos, in SQLite.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::model::{Channel, VideoSummary};

#[derive(Debug, thiserror::Error)]
#[error("Could not use the database: {0}")]
pub struct Error(#[from] rusqlite::Error);

/// A downloaded file.
#[derive(Debug, Clone, PartialEq)]
pub struct LibraryItem {
    pub video: VideoSummary,
    pub path: PathBuf,
    pub audio_only: bool,
    /// Unix time it finished downloading.
    pub added: i64,
}

pub struct Store {
    db: rusqlite::Connection,
}

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS subscriptions (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        avatar TEXT
    );
    CREATE TABLE IF NOT EXISTS watched (
        video_id TEXT PRIMARY KEY,
        at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS unavailable (
        video_id TEXT PRIMARY KEY
    );
    CREATE TABLE IF NOT EXISTS settings (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS downloads (
        path TEXT PRIMARY KEY,
        video_id TEXT NOT NULL,
        title TEXT NOT NULL,
        channel TEXT NOT NULL,
        channel_id TEXT,
        duration INTEGER,
        thumbnail TEXT,
        audio_only INTEGER NOT NULL,
        added INTEGER NOT NULL
    );
";

impl Store {
    /// Opens or creates the database, and the folder it lives in.
    pub fn open(path: &Path) -> Result<Store, Error> {
        if let Some(dir) = path.parent() {
            // If this fails, opening the database says why.
            let _ = std::fs::create_dir_all(dir);
        }
        let db = rusqlite::Connection::open(path)?;
        db.execute_batch(SCHEMA)?;
        // Databases from before channel logos.
        let has_avatar: i64 =
            db.query_row("SELECT COUNT(*) FROM pragma_table_info('subscriptions') WHERE name = 'avatar'", [], |r| {
                r.get(0)
            })?;
        if has_avatar == 0 {
            db.execute_batch("ALTER TABLE subscriptions ADD COLUMN avatar TEXT")?;
        }
        Ok(Store { db })
    }

    pub fn subscribe(&self, channel: &Channel) -> Result<(), Error> {
        self.db.execute(
            "INSERT INTO subscriptions (id, name, avatar) VALUES (?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET name = ?2, avatar = COALESCE(?3, avatar)",
            (&channel.id, &channel.name, &channel.avatar),
        )?;
        Ok(())
    }

    /// Remembers a channel's logo.
    pub fn set_avatar(&self, channel_id: &str, url: &str) -> Result<(), Error> {
        self.db.execute("UPDATE subscriptions SET avatar = ?2 WHERE id = ?1", (channel_id, url))?;
        Ok(())
    }

    pub fn unsubscribe(&self, channel_id: &str) -> Result<(), Error> {
        self.db.execute("DELETE FROM subscriptions WHERE id = ?1", [channel_id])?;
        Ok(())
    }

    pub fn is_subscribed(&self, channel_id: &str) -> Result<bool, Error> {
        let n: i64 =
            self.db.query_row("SELECT COUNT(*) FROM subscriptions WHERE id = ?1", [channel_id], |r| r.get(0))?;
        Ok(n > 0)
    }

    /// Subscriptions sorted by name.
    pub fn subscriptions(&self) -> Result<Vec<Channel>, Error> {
        let mut query = self.db.prepare("SELECT id, name, avatar FROM subscriptions ORDER BY name COLLATE NOCASE")?;
        let rows = query.query_map([], |r| Ok(Channel { id: r.get(0)?, name: r.get(1)?, avatar: r.get(2)? }))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Remembers that a video was watched.
    pub fn mark_watched(&self, video_id: &str) -> Result<(), Error> {
        self.db
            .execute("INSERT OR REPLACE INTO watched (video_id, at) VALUES (?1, strftime('%s', 'now'))", [video_id])?;
        Ok(())
    }

    /// The ids of all videos watched.
    pub fn watched(&self) -> Result<HashSet<String>, Error> {
        let mut query = self.db.prepare("SELECT video_id FROM watched")?;
        let rows = query.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Remembers that a video cannot be watched in this country.
    pub fn mark_unavailable(&self, video_id: &str) -> Result<(), Error> {
        self.db.execute("INSERT OR IGNORE INTO unavailable (video_id) VALUES (?1)", [video_id])?;
        Ok(())
    }

    /// The ids of the videos that cannot be watched in this country.
    pub fn unavailable(&self) -> Result<HashSet<String>, Error> {
        let mut query = self.db.prepare("SELECT video_id FROM unavailable")?;
        let rows = query.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>, Error> {
        let mut query = self.db.prepare("SELECT value FROM settings WHERE key = ?1")?;
        let mut rows = query.query_map([key], |r| r.get(0))?;
        Ok(rows.next().transpose()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), Error> {
        self.db.execute("INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)", [key, value])?;
        Ok(())
    }

    /// Records a download (replacing an earlier one of the same file).
    pub fn add_download(&self, item: &LibraryItem) -> Result<(), Error> {
        let v = &item.video;
        self.db.execute(
            "INSERT OR REPLACE INTO downloads
               (path, video_id, title, channel, channel_id, duration, thumbnail, audio_only, added)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            rusqlite::params![
                item.path.to_string_lossy(),
                v.id,
                v.title,
                v.channel,
                v.channel_id,
                v.duration.map(|d| d as i64),
                v.thumbnail,
                item.audio_only,
                item.added
            ],
        )?;
        Ok(())
    }

    /// Downloads, newest first.
    pub fn library(&self) -> Result<Vec<LibraryItem>, Error> {
        let mut query = self.db.prepare(
            "SELECT path, video_id, title, channel, channel_id, duration, thumbnail, audio_only, added
             FROM downloads ORDER BY added DESC, rowid DESC",
        )?;
        let rows = query.query_map([], |r| {
            Ok(LibraryItem {
                path: PathBuf::from(r.get::<_, String>(0)?),
                video: VideoSummary {
                    id: r.get(1)?,
                    title: r.get(2)?,
                    channel: r.get(3)?,
                    channel_id: r.get(4)?,
                    duration: r.get::<_, Option<i64>>(5)?.map(|d| d as u64),
                    thumbnail: r.get(6)?,
                    ..Default::default()
                },
                audio_only: r.get(7)?,
                added: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn remove_download(&self, path: &Path) -> Result<(), Error> {
        self.db.execute("DELETE FROM downloads WHERE path = ?1", [path.to_string_lossy()])?;
        Ok(())
    }

    /// Forgets downloads whose file was deleted; returns how many.
    pub fn forget_missing(&self) -> Result<usize, Error> {
        let missing: Vec<_> = self.library()?.into_iter().filter(|i| !i.path.exists()).collect();
        for item in &missing {
            self.remove_download(&item.path)?;
        }
        Ok(missing.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("deep/er/gnube.db")).unwrap();
        (dir, store)
    }

    fn channel(id: &str, name: &str) -> Channel {
        Channel { id: id.into(), name: name.into(), avatar: None }
    }

    fn item(dir: &Path, id: &str, added: i64) -> LibraryItem {
        let path = dir.join(format!("{id}.mkv"));
        std::fs::write(&path, b"video").unwrap();
        LibraryItem {
            video: VideoSummary {
                id: id.into(),
                title: format!("Title {id}"),
                channel: "Chan".into(),
                channel_id: Some("UC1".into()),
                duration: Some(61),
                thumbnail: Some("https://i/x.jpg".into()),
                ..Default::default()
            },
            path,
            audio_only: id.starts_with('a'),
            added,
        }
    }

    #[test]
    fn subscriptions_round_trip() {
        let (_dir, s) = store();
        s.subscribe(&channel("UC2", "zebra")).unwrap();
        s.subscribe(&channel("UC1", "Alpha")).unwrap();
        s.subscribe(&channel("UC1", "Alpha (renamed)")).unwrap();
        assert!(s.is_subscribed("UC1").unwrap());
        assert!(!s.is_subscribed("UC9").unwrap());
        assert_eq!(s.subscriptions().unwrap(), [channel("UC1", "Alpha (renamed)"), channel("UC2", "zebra")]);
        s.unsubscribe("UC1").unwrap();
        assert_eq!(s.subscriptions().unwrap(), [channel("UC2", "zebra")]);
    }

    #[test]
    fn channel_logos() {
        let (_dir, s) = store();
        let with = Channel { avatar: Some("https://a/logo".into()), ..channel("UC1", "A") };
        s.subscribe(&with).unwrap();
        s.subscribe(&channel("UC2", "B")).unwrap();
        assert_eq!(s.subscriptions().unwrap(), [with.clone(), channel("UC2", "B")]);
        s.set_avatar("UC2", "https://b/logo").unwrap();
        assert_eq!(s.subscriptions().unwrap()[1].avatar.as_deref(), Some("https://b/logo"));
        // Subscribing again without a logo keeps the one known.
        s.subscribe(&channel("UC1", "A")).unwrap();
        assert_eq!(s.subscriptions().unwrap()[0], with);
    }

    #[test]
    fn databases_from_before_logos_get_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gnube.db");
        let old = rusqlite::Connection::open(&path).unwrap();
        old.execute_batch(
            "CREATE TABLE subscriptions (id TEXT PRIMARY KEY, name TEXT NOT NULL);
             INSERT INTO subscriptions VALUES ('UC1', 'A');",
        )
        .unwrap();
        drop(old);
        let s = Store::open(&path).unwrap();
        assert_eq!(s.subscriptions().unwrap(), [channel("UC1", "A")]);
        s.set_avatar("UC1", "https://a/logo").unwrap();
        drop(s);
        let s = Store::open(&path).unwrap();
        assert_eq!(s.subscriptions().unwrap()[0].avatar.as_deref(), Some("https://a/logo"));
    }

    #[test]
    fn watched_videos() {
        let (_dir, s) = store();
        assert!(s.watched().unwrap().is_empty());
        s.mark_watched("abc").unwrap();
        s.mark_watched("def").unwrap();
        s.mark_watched("abc").unwrap();
        assert_eq!(s.watched().unwrap(), ["abc".to_string(), "def".to_string()].into());
    }

    #[test]
    fn videos_not_available_here() {
        let (_dir, s) = store();
        assert!(s.unavailable().unwrap().is_empty());
        s.mark_unavailable("abc").unwrap();
        s.mark_unavailable("abc").unwrap();
        assert_eq!(s.unavailable().unwrap(), ["abc".to_string()].into());
    }

    #[test]
    fn settings() {
        let (_dir, s) = store();
        assert_eq!(s.setting("sort").unwrap(), None);
        s.set_setting("sort", "views").unwrap();
        s.set_setting("sort", "unwatched").unwrap();
        assert_eq!(s.setting("sort").unwrap().as_deref(), Some("unwatched"));
    }

    #[test]
    fn data_survives_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gnube.db");
        Store::open(&path).unwrap().subscribe(&channel("UC1", "A")).unwrap();
        assert!(Store::open(&path).unwrap().is_subscribed("UC1").unwrap());
    }

    #[test]
    fn library_round_trip() {
        let (dir, s) = store();
        let old = item(dir.path(), "v1", 100);
        let new = item(dir.path(), "a2", 200);
        s.add_download(&old).unwrap();
        s.add_download(&new).unwrap();
        assert_eq!(s.library().unwrap(), [new.clone(), old.clone()]);
        // Downloading the same file again replaces the entry.
        let again = LibraryItem { added: 300, ..old.clone() };
        s.add_download(&again).unwrap();
        assert_eq!(s.library().unwrap(), [again, new.clone()]);
        s.remove_download(&old.path).unwrap();
        assert_eq!(s.library().unwrap(), [new]);
    }

    #[test]
    fn optional_fields_round_trip() {
        let (dir, s) = store();
        let mut bare = item(dir.path(), "v1", 1);
        bare.video.channel_id = None;
        bare.video.duration = None;
        bare.video.thumbnail = None;
        s.add_download(&bare).unwrap();
        assert_eq!(s.library().unwrap(), [bare]);
    }

    #[test]
    fn deleted_files_are_forgotten() {
        let (dir, s) = store();
        let kept = item(dir.path(), "v1", 1);
        let gone = item(dir.path(), "v2", 2);
        s.add_download(&kept).unwrap();
        s.add_download(&gone).unwrap();
        std::fs::remove_file(&gone.path).unwrap();
        assert_eq!(s.forget_missing().unwrap(), 1);
        assert_eq!(s.library().unwrap(), [kept]);
    }

    #[test]
    fn unusable_database() {
        let dir = tempfile::tempdir().unwrap();
        let err = Store::open(dir.path()).err().unwrap();
        assert!(err.to_string().starts_with("Could not use the database"));
        let file = dir.path().join("file");
        std::fs::write(&file, "").unwrap();
        assert!(Store::open(&file.join("sub/db")).is_err());
    }
}
