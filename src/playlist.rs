use rand::seq::SliceRandom;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayMode {
    /// Play tracks in order and loop back to the first track.
    SequentialLoop,
    /// Play all tracks in shuffled order, then reshuffle and loop.
    RandomLoop,
    /// Repeat the currently selected track indefinitely.
    SingleLoop,
}

impl PlayMode {
    pub fn label(self) -> &'static str {
        match self {
            PlayMode::SequentialLoop => "連続循環",
            PlayMode::RandomLoop => "ランダム循環",
            PlayMode::SingleLoop => "1曲リピート",
        }
    }

    pub fn next_mode(self) -> Self {
        match self {
            PlayMode::SequentialLoop => PlayMode::RandomLoop,
            PlayMode::RandomLoop => PlayMode::SingleLoop,
            PlayMode::SingleLoop => PlayMode::SequentialLoop,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub path: PathBuf,
    pub title: String,
}

impl Track {
    pub fn from_path(path: PathBuf) -> Self {
        let title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        Self { path, title }
    }
}

pub struct Playlist {
    tracks: Vec<Track>,
    current_index: Option<usize>,
    mode: PlayMode,
    shuffle_queue: Vec<usize>,
    history: Vec<usize>,
}

impl Default for Playlist {
    fn default() -> Self {
        Self::new()
    }
}

impl Playlist {
    pub fn new() -> Self {
        Self {
            tracks: Vec::new(),
            current_index: None,
            mode: PlayMode::SequentialLoop,
            shuffle_queue: Vec::new(),
            history: Vec::new(),
        }
    }

    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current_index
    }

    pub fn current_track(&self) -> Option<&Track> {
        self.current_index.and_then(|idx| self.tracks.get(idx))
    }

    pub fn mode(&self) -> PlayMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: PlayMode) {
        if self.mode != mode {
            self.mode = mode;
            self.rebuild_shuffle_queue();
        }
    }

    pub fn cycle_mode(&mut self) -> PlayMode {
        let next = self.mode.next_mode();
        self.set_mode(next);
        next
    }

    /// Add MP3 files to the playlist, skipping non-MP3 files and duplicate paths.
    /// Returns the number of newly added tracks.
    pub fn add_files<I>(&mut self, paths: I) -> usize
    where
        I: IntoIterator<Item = PathBuf>,
    {
        let mut added = 0;
        for path in paths {
            if !is_mp3_file(&path) {
                continue;
            }
            if self.tracks.iter().any(|t| t.path == path) {
                continue;
            }
            self.tracks.push(Track::from_path(path));
            added += 1;
        }
        if added > 0 {
            if self.current_index.is_none() && !self.tracks.is_empty() {
                self.current_index = Some(0);
            }
            self.rebuild_shuffle_queue();
        }
        added
    }

    /// Recursively scan a directory for MP3 files (sorted by path) and add them.
    pub fn add_folder(&mut self, dir: &Path) -> usize {
        let mut collected = Vec::new();
        collect_mp3s_recursive(dir, &mut collected);
        collected.sort();
        self.add_files(collected)
    }

    pub fn remove(&mut self, index: usize) {
        if index >= self.tracks.len() {
            return;
        }
        self.tracks.remove(index);
        self.history.retain(|&i| i != index);
        for h in &mut self.history {
            if *h > index {
                *h -= 1;
            }
        }

        self.current_index = match self.current_index {
            None => None,
            Some(_) if self.tracks.is_empty() => None,
            Some(cur) if cur == index => Some(cur.min(self.tracks.len() - 1)),
            Some(cur) if cur > index => Some(cur - 1),
            Some(cur) => Some(cur),
        };
        self.rebuild_shuffle_queue();
    }

    pub fn clear(&mut self) {
        self.tracks.clear();
        self.current_index = None;
        self.shuffle_queue.clear();
        self.history.clear();
    }

    pub fn move_up(&mut self, index: usize) {
        if index == 0 || index >= self.tracks.len() {
            return;
        }
        self.tracks.swap(index, index - 1);
        self.current_index = match self.current_index {
            Some(cur) if cur == index => Some(index - 1),
            Some(cur) if cur == index - 1 => Some(index),
            other => other,
        };
        self.rebuild_shuffle_queue();
    }

    pub fn move_down(&mut self, index: usize) {
        if index + 1 >= self.tracks.len() {
            return;
        }
        self.tracks.swap(index, index + 1);
        self.current_index = match self.current_index {
            Some(cur) if cur == index => Some(index + 1),
            Some(cur) if cur == index + 1 => Some(index),
            other => other,
        };
        self.rebuild_shuffle_queue();
    }

    pub fn select(&mut self, index: usize) -> Option<&Track> {
        if index >= self.tracks.len() {
            return None;
        }
        if let Some(cur) = self.current_index {
            if cur != index {
                self.push_history(cur);
            }
        }
        self.current_index = Some(index);
        self.shuffle_queue.retain(|&i| i != index);
        self.tracks.get(index)
    }

    /// Advance to the next track according to the active `PlayMode`.
    pub fn next_track(&mut self) -> Option<&Track> {
        let len = self.tracks.len();
        if len == 0 {
            self.current_index = None;
            return None;
        }

        let next_idx = match self.mode {
            PlayMode::SingleLoop => self.current_index.unwrap_or(0).min(len - 1),
            PlayMode::SequentialLoop => match self.current_index {
                Some(cur) => {
                    self.push_history(cur);
                    (cur + 1) % len
                }
                None => 0,
            },
            PlayMode::RandomLoop => {
                if let Some(cur) = self.current_index {
                    self.push_history(cur);
                }
                if self.shuffle_queue.is_empty() {
                    self.refill_shuffle_queue(self.current_index);
                }
                self.shuffle_queue.pop().unwrap_or(0)
            }
        };

        self.current_index = Some(next_idx);
        self.tracks.get(next_idx)
    }

    /// Move to the previous track.
    pub fn prev_track(&mut self) -> Option<&Track> {
        let len = self.tracks.len();
        if len == 0 {
            self.current_index = None;
            return None;
        }

        let prev_idx = match self.mode {
            PlayMode::SingleLoop => self.current_index.unwrap_or(0).min(len - 1),
            PlayMode::SequentialLoop => match self.current_index {
                Some(0) | None => len - 1,
                Some(cur) => cur - 1,
            },
            PlayMode::RandomLoop => {
                if let Some(prev) = self.history.pop() {
                    prev.min(len - 1)
                } else {
                    match self.current_index {
                        Some(0) | None => len - 1,
                        Some(cur) => cur - 1,
                    }
                }
            }
        };

        self.current_index = Some(prev_idx);
        self.tracks.get(prev_idx)
    }

    fn push_history(&mut self, index: usize) {
        const MAX_HISTORY: usize = 256;
        if self.history.len() >= MAX_HISTORY {
            self.history.remove(0);
        }
        self.history.push(index);
    }

    fn rebuild_shuffle_queue(&mut self) {
        if self.mode == PlayMode::RandomLoop {
            self.refill_shuffle_queue(self.current_index);
        } else {
            self.shuffle_queue.clear();
        }
    }

    fn refill_shuffle_queue(&mut self, exclude: Option<usize>) {
        let len = self.tracks.len();
        self.shuffle_queue.clear();
        if len == 0 {
            return;
        }
        let mut indices: Vec<usize> = (0..len).collect();
        let mut rng = rand::thread_rng();
        indices.shuffle(&mut rng);

        // Avoid immediately repeating the just-played track when starting a new cycle.
        if len > 1 {
            if let Some(ex) = exclude {
                if indices.last() == Some(&ex) {
                    indices.swap(0, len - 1);
                }
            }
        }
        self.shuffle_queue = indices;
    }
}

fn is_mp3_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("mp3"))
        .unwrap_or(false)
}

fn collect_mp3s_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_mp3s_recursive(&path, out);
        } else if is_mp3_file(&path) {
            out.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn sample_paths(count: usize) -> Vec<PathBuf> {
        (0..count)
            .map(|i| PathBuf::from(format!("track_{i}.mp3")))
            .collect()
    }

    #[test]
    fn sequential_loop_wraps_around() {
        let mut pl = Playlist::new();
        pl.add_files(sample_paths(3));
        assert_eq!(pl.current_index(), Some(0));

        assert_eq!(pl.next_track().unwrap().title, "track_1");
        assert_eq!(pl.next_track().unwrap().title, "track_2");
        assert_eq!(pl.next_track().unwrap().title, "track_0");
        assert_eq!(pl.prev_track().unwrap().title, "track_2");
    }

    #[test]
    fn random_loop_visits_all_tracks_per_cycle() {
        let mut pl = Playlist::new();
        pl.add_files(sample_paths(5));
        pl.set_mode(PlayMode::RandomLoop);

        // First track is index 0; next 4 should cover remaining 1..5 without repeats
        let mut seen = HashSet::new();
        seen.insert(pl.current_index().unwrap());
        for _ in 0..4 {
            pl.next_track().unwrap();
            seen.insert(pl.current_index().unwrap());
        }
        assert_eq!(seen.len(), 5);

        // Subsequent cycle also continues indefinitely
        for _ in 0..10 {
            assert!(pl.next_track().is_some());
        }
    }

    #[test]
    fn single_loop_stays_on_current_track() {
        let mut pl = Playlist::new();
        pl.add_files(sample_paths(3));
        pl.select(1);
        pl.set_mode(PlayMode::SingleLoop);
        assert_eq!(pl.next_track().unwrap().title, "track_1");
        assert_eq!(pl.next_track().unwrap().title, "track_1");
    }

    #[test]
    fn filters_non_mp3_and_duplicates() {
        let mut pl = Playlist::new();
        let added = pl.add_files(vec![
            PathBuf::from("a.mp3"),
            PathBuf::from("b.MP3"),
            PathBuf::from("c.wav"),
            PathBuf::from("a.mp3"),
        ]);
        assert_eq!(added, 2);
        assert_eq!(pl.len(), 2);
    }
}
