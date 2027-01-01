//! Lo que suena, de cualquier app que use los controles multimedia de Windows (Spotify, navegadores…).
//!
//! Un hilo aparte espera avisos de Windows: no hay sondeo.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::Result;

use super::{WM_MEDIA, pictures};
use crate::gifs::{self, Picture};

#[derive(Clone)]
pub struct Cover {
    /// Distinto para cada portada: nombra su imagen ya cargada.
    pub id: u32,
    pub picture: Arc<Picture>,
    pub color: (f32, f32, f32),
}

#[derive(Clone)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub cover: Option<Cover>,
    /// En segundos. Cero si la app no lo dice.
    length: f64,
    position: f64,
    read_at: Instant,
}

impl Track {
    /// Avance de 0 a 1; `None` si la app no informa la duración.
    pub fn progress(&self) -> Option<f32> {
        let extra = if self.playing { self.read_at.elapsed().as_secs_f64() } else { 0.0 };
        (self.length > 1.0).then(|| ((self.position + extra) / self.length).clamp(0.0, 1.0) as f32)
    }

    pub fn times(&self) -> Option<(String, String)> {
        let text = |s: f64| format!("{}:{:02}", s as u64 / 60, s as u64 % 60);
        Some((text(self.progress()? as f64 * self.length), text(self.length)))
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Command {
    Toggle,
    Next,
    Previous,
    /// De 0 a 1.
    Seek(f32),
}

enum Message {
    Changed,
    Do(Command),
}

pub struct Media {
    now: Arc<Mutex<Option<Track>>>,
    send: Sender<Message>,
}

impl Media {
    pub fn start(hwnd: HWND) -> Self {
        let now = Arc::new(Mutex::new(None));
        let (send, receive) = channel();
        let (shared, sender, window) = (now.clone(), send.clone(), hwnd.0 as isize);
        if cfg!(feature = "wine") {
            // Un atardecer sobre el mar.
            let pixels = (0..96 * 96i32).flat_map(|i| {
                let (x, y) = (i % 96, i / 96);
                let sun = (x - 48).pow(2) + (y - 44).pow(2) < 22 * 22;
                let k = |from: i32, to: i32| (from + (to - from) * y / 95) as u8;
                if y > 58 && (y / 5) % 2 == 0 { [150, 48, 70, 255] } else if sun { [120, 214, 255, 255] } else { [k(130, 170), k(110, 40), k(255, 90), 255] }
            });
            let pixels = pixels.collect();
            let picture = Picture { width: 96, height: 96, pixels };
            let cover = Some(Cover { id: 1, color: gifs::vivid(&picture), picture: Arc::new(picture) });
            let track = Track { title: "Marea alta".into(), artist: "Artista de ejemplo".into(), playing: true, cover, length: 200.0, position: 80.0, read_at: Instant::now() };
            *shared.lock().unwrap() = Some(track);
        } else {
            std::thread::spawn(move || {
                let _ = listen(window, &shared, sender, receive);
            });
        }
        Self { now, send }
    }

    pub fn track(&self) -> Option<Track> {
        self.now.lock().unwrap().clone()
    }

    pub fn run(&self, command: Command) {
        let _ = self.send.send(Message::Do(command));
    }
}

fn listen(window: isize, shared: &Mutex<Option<Track>>, send: Sender<Message>, receive: Receiver<Message>) -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let manager = Manager::RequestAsync()?.join()?;
    let s = send.clone();
    manager.SessionsChanged(&TypedEventHandler::new(move |_, _| {
        let _ = s.send(Message::Changed);
        Ok(())
    }))?;
    let mut watched: Vec<(Session, [i64; 3])> = Vec::new();
    let mut cover: Option<(String, Cover)> = None;
    let mut next_id = 1;
    let _ = send.send(Message::Changed);
    while let Ok(first) = receive.recv() {
        // Un cambio de canción llega como varios avisos: se atienden juntos.
        for m in std::iter::once(first).chain(receive.try_iter()) {
            if let Message::Do(c) = m
                && let Some((s, _)) = watched.iter().find(|(s, _)| playing(s)).or(watched.first())
            {
                let _ = run(s, c);
            }
        }
        let current: Vec<Session> = manager.GetSessions().map(|v| v.into_iter().collect()).unwrap_or_default();
        watched.retain(|(s, tokens)| {
            let keep = current.contains(s);
            if !keep {
                let _ = s.RemoveMediaPropertiesChanged(tokens[0]);
                let _ = s.RemovePlaybackInfoChanged(tokens[1]);
                let _ = s.RemoveTimelinePropertiesChanged(tokens[2]);
            }
            keep
        });
        for s in current {
            if !watched.iter().any(|(w, _)| *w == s)
                && let Ok(tokens) = watch(&s, &send)
            {
                watched.push((s, tokens));
            }
        }
        // La que suena; si ninguna suena, la que Windows considera actual.
        let chosen = watched.iter().map(|(s, _)| s).find(|s| playing(s)).cloned().or_else(|| manager.GetCurrentSession().ok());
        let track = chosen.and_then(|s| read(&s, &mut cover, &mut next_id).ok()).filter(|t| !t.title.is_empty());
        *shared.lock().unwrap() = track;
        let _ = unsafe { PostMessageW(Some(HWND(window as *mut _)), WM_MEDIA, WPARAM(0), LPARAM(0)) };
    }
    Ok(())
}

fn watch(s: &Session, send: &Sender<Message>) -> Result<[i64; 3]> {
    macro_rules! tell {
        () => {{
            let send = send.clone();
            TypedEventHandler::new(move |_, _| {
                let _ = send.send(Message::Changed);
                Ok(())
            })
        }};
    }
    Ok([s.MediaPropertiesChanged(&tell!())?, s.PlaybackInfoChanged(&tell!())?, s.TimelinePropertiesChanged(&tell!())?])
}

fn playing(s: &Session) -> bool {
    s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).is_ok_and(|p| p == Status::Playing)
}

fn run(s: &Session, c: Command) -> Result<()> {
    match c {
        Command::Toggle => s.TryTogglePlayPauseAsync()?.join()?,
        Command::Next => s.TrySkipNextAsync()?.join()?,
        Command::Previous => s.TrySkipPreviousAsync()?.join()?,
        Command::Seek(to) => {
            let end = s.GetTimelineProperties()?.EndTime()?.Duration;
            s.TryChangePlaybackPositionAsync((end as f64 * to as f64) as i64)?.join()?
        }
    };
    Ok(())
}

fn read(s: &Session, cover: &mut Option<(String, Cover)>, next_id: &mut u32) -> Result<Track> {
    const TICKS: f64 = 1e7;
    let p = s.TryGetMediaPropertiesAsync()?.join()?;
    let (title, artist) = (p.Title()?.to_string(), p.Artist()?.to_string());
    let bytes = p.Thumbnail().ok().and_then(|t| download(&t).ok()).unwrap_or_default();
    // La portada suele llegar después que el título: se compara el contenido, no el nombre.
    let print = format!("{}:{:?}", bytes.len(), bytes.iter().step_by(bytes.len() / 64 + 1).collect::<Vec<_>>());
    if cover.as_ref().is_none_or(|(old, _)| *old != print) {
        *cover = pictures::decode(&bytes, 160, 160).map(|picture| {
            *next_id += 1;
            (print, Cover { id: *next_id, color: gifs::vivid(&picture), picture: Arc::new(picture) })
        });
    }
    let playing = playing(s);
    let (mut length, mut position) = (0.0, 0.0);
    if let Ok(t) = s.GetTimelineProperties() {
        length = t.EndTime()?.Duration as f64 / TICKS;
        position = t.Position()?.Duration as f64 / TICKS;
        // La posición es la del último aviso, que puede tener ya unos segundos.
        let age = (now_ticks() - t.LastUpdatedTime()?.UniversalTime) as f64 / TICKS;
        if playing && (0.0..86_400.0).contains(&age) {
            position += age;
        }
    }
    Ok(Track { title, artist, playing, cover: cover.as_ref().map(|c| c.1.clone()), length, position, read_at: Instant::now() })
}

fn now_ticks() -> i64 {
    let t = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    (t.dwHighDateTime as i64) << 32 | t.dwLowDateTime as i64
}

fn download(t: &IRandomAccessStreamReference) -> Result<Vec<u8>> {
    let stream = t.OpenReadAsync()?.join()?;
    let size = stream.Size()?.min(8 << 20) as u32;
    let reader = DataReader::CreateDataReader(&stream)?;
    reader.LoadAsync(size)?.join()?;
    let mut bytes = vec![0; reader.UnconsumedBufferLength()? as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}
