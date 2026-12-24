use crate::download::{self, Failure};
use crate::session::Session;
use serde::{Deserialize, Serialize};
use std::sync::atomic::AtomicBool;

#[derive(Deserialize)]
struct Metadata {
    title: Option<String>,
    entries: Vec<Option<Video>>,
}

#[derive(Deserialize)]
struct Video {
    id: Option<String>,
    title: Option<String>,
    availability: Option<String>,
    duration: Option<f64>,
    live_status: Option<String>,
    playlist_index: Option<usize>,
}

#[derive(Serialize, Debug)]
pub struct Playlist {
    #[serde(skip)]
    url: String,
    title: String,
    entries: Vec<Entry>,
}

#[derive(Serialize, Debug)]
struct Entry {
    #[serde(skip)]
    id: String,
    position: usize,
    title: String,
    duration: Option<f64>,
    available: bool,
}

impl Playlist {
    fn new(url: String, data: Metadata) -> Result<Self, Failure> {
        let entries: Vec<_> = data
            .entries
            .into_iter()
            .enumerate()
            .map(|(i, raw)| {
                let position = raw.as_ref().and_then(|v| v.playlist_index).unwrap_or(i + 1);
                let id = raw.as_ref().and_then(|v| v.id.clone()).unwrap_or_default();
                let title = raw
                    .as_ref()
                    .and_then(|v| v.title.clone())
                    .unwrap_or_else(|| "Unavailable video".into());
                let available = download::valid_video_id(&id)
                    && raw.as_ref().is_some_and(|v| {
                        !matches!(
                            v.availability.as_deref(),
                            Some("private" | "premium_only" | "subscriber_only")
                        ) && !matches!(v.live_status.as_deref(), Some("is_live" | "is_upcoming"))
                    })
                    && !matches!(
                        title.as_str(),
                        "[Private video]" | "[Deleted video]" | "Unavailable video"
                    );
                Entry {
                    id,
                    title,
                    position,
                    duration: raw.and_then(|v| v.duration),
                    available,
                }
            })
            .collect();
        if !entries.iter().any(|e| e.available) {
            return Err("No downloadable videos were found in this playlist.".into());
        }
        Ok(Self {
            url,
            title: data.title.unwrap_or_else(|| "YouTube playlist".into()),
            entries,
        })
    }

    pub fn item(&self, url: &str, index: usize) -> Option<(String, usize)> {
        let item = self.entries.get(index)?;
        (self.url == url && item.available).then(|| {
            (
                format!("https://www.youtube.com/watch?v={}", item.id),
                item.position,
            )
        })
    }

    pub fn load(
        url: String,
        session: Option<&Session>,
        cancelled: &AtomicBool,
    ) -> Result<Self, Failure> {
        let (mut cmd, _file) = download::command(session)?;
        cmd.args([
            "--flat-playlist",
            "--yes-playlist",
            "--skip-download",
            "--dump-single-json",
            "--no-progress",
            "--",
            &url,
        ]);
        let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
        let metadata = download::invoke(cmd, scratch.path(), cancelled, |stdout| {
            serde_json::from_reader::<_, Metadata>(stdout)
        })?
        .map_err(|_| "Couldn’t read this playlist. Check the link and try again.")?;
        Self::new(url, metadata)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_indices_and_checks_entries_before_queueing() {
        let fixture = serde_json::json!({"title":"Test", "entries":[
            null, {"id":"AbcDef12345","title":"[Private video]"},
            {"id":"https://example.com","title":"An external link"},
            {"id":"a_B-c012345","title":"Example","duration":20},
            {"id":"a_B-c012345","title":"Repeat","playlist_index":12}
        ]});
        let list = Playlist::new("list".into(), serde_json::from_value(fixture).unwrap()).unwrap();
        for index in [0, 1, 2, 5] {
            assert!(list.item("list", index).is_none());
        }
        assert!(list.item("other", 3).is_none());
        assert_eq!(list.item("list", 3).unwrap().1, 4);
        assert_eq!(list.item("list", 4).unwrap().1, 12);
    }
}
