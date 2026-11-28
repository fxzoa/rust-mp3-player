use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink, Source};
use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug, Clone)]
pub struct PlayerSnapshot {
    pub state: PlaybackState,
    pub position: Duration,
    pub duration: Option<Duration>,
    pub volume: f32,
    pub finished_counter: u64,
    pub last_error: Option<String>,
}

impl Default for PlayerSnapshot {
    fn default() -> Self {
        Self {
            state: PlaybackState::Stopped,
            position: Duration::ZERO,
            duration: None,
            volume: 1.0,
            finished_counter: 0,
            last_error: None,
        }
    }
}

enum PlayerCommand {
    PlayFile(PathBuf),
    Pause,
    Resume,
    Stop,
    SetVolume(f32),
    Seek(Duration),
}

pub struct AudioPlayer {
    tx: Sender<PlayerCommand>,
    snapshot: Arc<Mutex<PlayerSnapshot>>,
}

impl Default for AudioPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioPlayer {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let snapshot = Arc::new(Mutex::new(PlayerSnapshot::default()));
        let worker_snapshot = Arc::clone(&snapshot);

        thread::spawn(move || audio_worker(rx, worker_snapshot));

        Self { tx, snapshot }
    }

    pub fn snapshot(&self) -> PlayerSnapshot {
        self.snapshot
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    pub fn play_file(&self, path: PathBuf) {
        let _ = self.tx.send(PlayerCommand::PlayFile(path));
    }

    pub fn pause(&self) {
        let _ = self.tx.send(PlayerCommand::Pause);
    }

    pub fn resume(&self) {
        let _ = self.tx.send(PlayerCommand::Resume);
    }

    pub fn stop(&self) {
        let _ = self.tx.send(PlayerCommand::Stop);
    }

    pub fn set_volume(&self, volume: f32) {
        let _ = self.tx.send(PlayerCommand::SetVolume(volume.clamp(0.0, 1.5)));
    }

    pub fn seek(&self, pos: Duration) {
        let _ = self.tx.send(PlayerCommand::Seek(pos));
    }
}

struct AudioContext {
    _stream: OutputStream,
    handle: OutputStreamHandle,
}

fn init_audio_output() -> Result<AudioContext, String> {
    OutputStream::try_default()
        .map(|(stream, handle)| AudioContext {
            _stream: stream,
            handle,
        })
        .map_err(|e| format!("オーディオ出力デバイスの初期化に失敗しました: {e}"))
}

fn audio_worker(rx: Receiver<PlayerCommand>, snapshot: Arc<Mutex<PlayerSnapshot>>) {
    let mut audio_ctx = init_audio_output();
    let mut sink: Option<Sink> = None;
    let mut current_volume: f32 = 1.0;

    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(cmd) => match cmd {
                PlayerCommand::PlayFile(path) => {
                    if audio_ctx.is_err() {
                        audio_ctx = init_audio_output();
                    }
                    let Ok(ctx) = &audio_ctx else {
                        if let Ok(mut s) = snapshot.lock() {
                            s.state = PlaybackState::Stopped;
                            s.last_error = audio_ctx.as_ref().err().cloned();
                        }
                        continue;
                    };

                    if let Some(old_sink) = sink.take() {
                        old_sink.stop();
                    }

                    match load_and_play(&ctx.handle, &path, current_volume) {
                        Ok((new_sink, total_dur)) => {
                            sink = Some(new_sink);
                            if let Ok(mut s) = snapshot.lock() {
                                s.state = PlaybackState::Playing;
                                s.position = Duration::ZERO;
                                s.duration = total_dur;
                                s.last_error = None;
                            }
                        }
                        Err(err) => {
                            if let Ok(mut s) = snapshot.lock() {
                                s.state = PlaybackState::Stopped;
                                s.position = Duration::ZERO;
                                s.duration = None;
                                s.last_error = Some(err);
                            }
                        }
                    }
                }
                PlayerCommand::Pause => {
                    if let Some(active) = &sink {
                        active.pause();
                        if let Ok(mut s) = snapshot.lock() {
                            if s.state == PlaybackState::Playing {
                                s.state = PlaybackState::Paused;
                            }
                        }
                    }
                }
                PlayerCommand::Resume => {
                    if let Some(active) = &sink {
                        active.play();
                        if let Ok(mut s) = snapshot.lock() {
                            if s.state == PlaybackState::Paused {
                                s.state = PlaybackState::Playing;
                            }
                        }
                    }
                }
                PlayerCommand::Stop => {
                    if let Some(old_sink) = sink.take() {
                        old_sink.stop();
                    }
                    if let Ok(mut s) = snapshot.lock() {
                        s.state = PlaybackState::Stopped;
                        s.position = Duration::ZERO;
                    }
                }
                PlayerCommand::SetVolume(vol) => {
                    current_volume = vol.clamp(0.0, 1.5);
                    if let Some(active) = &sink {
                        active.set_volume(current_volume);
                    }
                    if let Ok(mut s) = snapshot.lock() {
                        s.volume = current_volume;
                    }
                }
                PlayerCommand::Seek(pos) => {
                    if let Some(active) = &sink {
                        match active.try_seek(pos) {
                            Ok(()) => {
                                if let Ok(mut s) = snapshot.lock() {
                                    s.position = pos;
                                }
                            }
                            Err(err) => {
                                if let Ok(mut s) = snapshot.lock() {
                                    s.last_error = Some(format!("シークに失敗しました: {err:?}"));
                                }
                            }
                        }
                    }
                }
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }

        if let Some(active) = &sink {
            if let Ok(mut s) = snapshot.lock() {
                s.position = active.get_pos();
                if active.empty() && s.state == PlaybackState::Playing {
                    s.state = PlaybackState::Stopped;
                    s.position = Duration::ZERO;
                    s.finished_counter = s.finished_counter.saturating_add(1);
                    sink = None;
                }
            }
        }
    }
}

fn load_and_play(
    handle: &OutputStreamHandle,
    path: &PathBuf,
    volume: f32,
) -> Result<(Sink, Option<Duration>), String> {
    let file = File::open(path).map_err(|e| format!("ファイルを開けません ({}): {e}", path.display()))?;
    let decoder = Decoder::new(BufReader::new(file))
        .map_err(|e| format!("MP3デコードに失敗しました ({}): {e}", path.display()))?;
    let total_dur = decoder.total_duration();

    let new_sink = Sink::try_new(handle)
        .map_err(|e| format!("再生Sinkの作成に失敗しました: {e}"))?;
    new_sink.set_volume(volume);
    new_sink.append(decoder);
    new_sink.play();

    Ok((new_sink, total_dur))
}
