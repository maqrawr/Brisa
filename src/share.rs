//! Compartir con el teléfono por la red de casa, sin instalar nada en él: Brisa enseña un código, el teléfono abre una
//! página y por ahí se mandan archivos en los dos sentidos.
//!
//! Solo escucha mientras se comparte. Nombres, listas y archivos viajan en sobres cerrados (`seal.rs`) con un secreto nuevo
//! cada vez, que está en el código y nunca pasa por la red: en la dirección va tras `#`, y eso el navegador no lo manda. Lo
//! que llega nunca reemplaza un archivo ni se abre solo.
//!
//! Lo que no cubre: la página se entrega por HTTP, así que alguien que controle la red y la cambie por otra al vuelo podría
//! quedarse con el secreto.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::seal::{self, Secret};

const PAGE: &str = include_str!("share.html");
const CIPHER: &str = include_str!("cifra.js");
/// Cada archivo va en partes de este tamaño, cada una en su sobre. El mismo número está en la página.
const PART: usize = 4 << 20;
/// Lo más grande que se acepta de una vez.
const LARGEST: u64 = 32 << 30;
const AT_ONCE: usize = 12;
const PATIENCE: Duration = Duration::from_secs(30);
/// Cuánto se espera la siguiente parte antes de darlo por cortado.
const LOST: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Un teléfono abrió la página.
    Visit(String),
    Start { id: u32, from: String, path: PathBuf, total: u64 },
    Progress { id: u32, bytes: u64 },
    /// `None`: se canceló o se cortó.
    End { id: u32, path: Option<PathBuf> },
}

/// Un archivo que está llegando.
struct Incoming {
    id: u32,
    half: PathBuf,
    file: File,
    name: String,
    total: u64,
    done: u64,
    /// La parte que toca.
    next: u64,
    at: Instant,
    told: Instant,
}

enum Upload {
    Live(Box<Incoming>),
    /// Llegó entero.
    Done,
    /// Se canceló o se cortó.
    Gone,
}

struct Inner {
    /// Lo que va en la dirección: solo dice que se escaneó este código. No protege nada por sí mismo.
    key: String,
    secret: Secret,
    /// Por el nombre que les dio el teléfono. Los terminados se quedan: así repetir lo ya mandado no crea otro archivo.
    uploads: Mutex<HashMap<String, Arc<Mutex<Upload>>>>,
    visitor: Mutex<String>,
    folder: PathBuf,
    offers: Mutex<Vec<PathBuf>>,
    cancelled: Mutex<HashSet<u32>>,
    stop: AtomicBool,
    next: AtomicU32,
    busy: AtomicUsize,
    last: Mutex<Instant>,
    tell: Box<dyn Fn(Event) + Send + Sync>,
}

pub struct Server {
    inner: Arc<Inner>,
    address: SocketAddr,
}

impl Server {
    pub fn start(ip: IpAddr, folder: PathBuf, tell: impl Fn(Event) + Send + Sync + 'static) -> io::Result<Self> {
        let listener = TcpListener::bind((ip, 47_810)).or_else(|_| TcpListener::bind((ip, 0)))?;
        let address = listener.local_addr()?;
        let inner = Arc::new(Inner {
            key: seal::hex(&seal::random::<8>()?),
            secret: Secret(seal::random()?),
            uploads: Default::default(),
            visitor: Default::default(),
            folder,
            offers: Default::default(),
            cancelled: Default::default(),
            stop: AtomicBool::new(false),
            next: AtomicU32::new(1),
            busy: AtomicUsize::new(0),
            last: Mutex::new(Instant::now()),
            tell: Box::new(tell),
        });
        let shared = inner.clone();
        std::thread::spawn(move || {
            while !shared.stop.load(Ordering::Relaxed) {
                shared.sweep(false);
                std::thread::sleep(Duration::from_millis(300));
            }
        });
        let shared = inner.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if shared.stop.load(Ordering::Relaxed) {
                    return;
                }
                let Ok(stream) = stream else {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                };
                if shared.busy.fetch_add(1, Ordering::Relaxed) >= AT_ONCE {
                    shared.busy.fetch_sub(1, Ordering::Relaxed);
                    continue;
                }
                let shared = shared.clone();
                std::thread::spawn(move || {
                    let _ = shared.serve(&stream);
                    let _ = stream.shutdown(Shutdown::Both);
                    shared.busy.fetch_sub(1, Ordering::Relaxed);
                });
            }
        });
        Ok(Self { inner, address })
    }

    pub fn url(&self) -> String {
        format!("http://{}/{}/#{}", self.address, self.inner.key, seal::hex(&self.inner.secret.0))
    }

    pub fn offer(&self, path: PathBuf) {
        let mut all = self.inner.offers.lock().unwrap();
        if !all.contains(&path) {
            all.push(path);
        }
        *self.inner.last.lock().unwrap() = Instant::now();
    }

    pub fn offers(&self) -> Vec<PathBuf> {
        self.inner.offers.lock().unwrap().clone()
    }

    pub fn cancel(&self, id: u32) {
        self.inner.cancelled.lock().unwrap().insert(id);
    }

    /// Cuánto hace que nadie con el código lo usa.
    pub fn quiet(&self) -> Duration {
        self.inner.last.lock().unwrap().elapsed()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::Relaxed);
        self.inner.sweep(true);
        // Despierta al hilo que espera conexiones para que vea que ya terminó.
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(200));
    }
}

struct Request {
    method: String,
    path: String,
    query: String,
    length: Option<u64>,
    agent: String,
}

fn read_request(from: &mut impl BufRead) -> Option<Request> {
    // Cabeceras enormes o a cuentagotas: fuera.
    let mut head = from.take(16 << 10);
    let mut line = String::new();
    head.read_line(&mut line).ok()?;
    let mut words = line.split_whitespace();
    let (method, target) = (words.next()?.to_string(), words.next()?.to_string());
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let mut r = Request { method, path: path.into(), query: query.into(), length: None, agent: String::new() };
    loop {
        line.clear();
        if head.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let Some((name, value)) = line.trim_end().split_once(':') else {
            return line.trim_end().is_empty().then_some(r);
        };
        match name.to_ascii_lowercase().as_str() {
            "content-length" => r.length = Some(value.trim().parse().ok()?),
            "user-agent" => r.agent = value.trim().into(),
            _ => {}
        }
    }
}

fn answer(mut to: &TcpStream, status: &str, kind: &str, extra: &str, body: &[u8]) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n{extra}\r\n",
        body.len()
    );
    to.write_all(head.as_bytes())?;
    to.write_all(body)
}

impl Inner {
    fn serve(&self, stream: &TcpStream) -> io::Result<()> {
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        let mut from = BufReader::with_capacity(64 << 10, stream);
        let Some(r) = read_request(&mut from) else { return Ok(()) };
        let nothing = || answer(stream, "404 Not Found", "text/plain", "", b"");
        let Some(rest) = r.path.strip_prefix('/').and_then(|p| p.split_once('/')).filter(|(key, _)| same(key, &self.key)).map(|(_, rest)| rest) else { return nothing() };
        if (r.method.as_str(), rest) == ("GET", "") {
            let policy = "Content-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n";
            return answer(stream, "200 OK", "text/html; charset=utf-8", policy, PAGE.replace("/*CIFRA*/", CIPHER).as_bytes());
        }
        // Todo lo demás llega en un sobre: si no abre, quien pregunta no tiene el código.
        let size = r.length.filter(|n| r.method == "POST" && *n <= (PART + seal::EXTRA) as u64);
        let Some(size) = size else { return nothing() };
        let mut body = Vec::new();
        (&mut from).take(size).read_to_end(&mut body)?;
        if body.len() as u64 != size {
            return Ok(());
        }
        let about = if r.query.is_empty() { rest.to_string() } else { format!("{rest}?{}", r.query) };
        let Some(body) = self.secret.open(&about, &body) else { return nothing() };
        *self.last.lock().unwrap() = Instant::now();
        let numbers: Vec<&str> = r.query.split('/').collect();
        match (rest, numbers.as_slice()) {
            ("lista", _) => {
                let who = device(&r.agent);
                let new = std::mem::replace(&mut *self.visitor.lock().unwrap(), who.clone()) != who;
                if new {
                    (self.tell)(Event::Visit(who));
                }
                let list: Vec<_> = self.offers.lock().unwrap().iter().map(|p| (name_of(p), std::fs::metadata(p).map_or(0, |m| m.len()))).collect();
                self.reply(stream, &about, serde_json::to_string(&list).unwrap_or_default().as_bytes())
            }
            ("bajar", [which, part]) => {
                let path = which.parse::<usize>().ok().and_then(|i| self.offers.lock().unwrap().get(i).cloned());
                let from = part.parse::<u64>().ok().and_then(|p| p.checked_mul(PART as u64));
                let (Some(mut file), Some(from)) = (path.and_then(|p| File::open(p).ok()), from) else { return nothing() };
                file.seek(SeekFrom::Start(from))?;
                let mut some = Vec::new();
                file.take(PART as u64).read_to_end(&mut some)?;
                self.reply(stream, &about, &some)
            }
            ("subir", [name, part]) => {
                let Ok(part) = part.parse() else { return nothing() };
                let ok = self.receive(name, part, &body, &r.agent);
                answer(stream, if ok { "200 OK" } else { "410 Gone" }, "text/plain", "", b"")
            }
            _ => nothing(),
        }
    }

    fn reply(&self, stream: &TcpStream, about: &str, plain: &[u8]) -> io::Result<()> {
        // Con otro propósito que la pregunta: nadie puede devolverla como si fuera la respuesta.
        answer(stream, "200 OK", "application/octet-stream", "", &self.secret.seal(&format!("respuesta {about}"), plain)?)
    }

    /// Una parte de un archivo que llega. La primera dice cómo se llama y cuánto mide. `false`: ya no se quiere.
    fn receive(&self, key: &str, part: u64, body: &[u8], agent: &str) -> bool {
        if part == 0 {
            let mut all = self.uploads.lock().unwrap();
            if self.stop.load(Ordering::Relaxed) || all.contains_key(key) {
                return !self.stop.load(Ordering::Relaxed);
            }
            let begun = serde_json::from_slice::<(String, u64)>(body).ok().filter(|(_, total)| *total <= LARGEST);
            let Some(new) = begun.and_then(|(name, total)| self.begin(clean(&name), total, agent).ok()) else { return false };
            let whole = new.total == 0;
            let slot = Arc::new(Mutex::new(Upload::Live(Box::new(new))));
            all.insert(key.into(), slot.clone());
            drop(all);
            return !whole || self.finish(&mut slot.lock().unwrap());
        }
        let Some(slot) = self.uploads.lock().unwrap().get(key).cloned() else { return false };
        let mut slot = slot.lock().unwrap();
        let live = match &mut *slot {
            Upload::Live(live) => live,
            Upload::Done => return true,
            Upload::Gone => return false,
        };
        // Repetida: el teléfono no oyó que ya había llegado.
        if part < live.next {
            return true;
        }
        let fits = part == live.next && !body.is_empty() && live.done + body.len() as u64 <= live.total;
        if !fits || live.file.write_all(body).is_err() {
            self.abandon(&mut slot);
            return false;
        }
        (live.done, live.next, live.at) = (live.done + body.len() as u64, part + 1, Instant::now());
        if live.done == live.total {
            return self.finish(&mut slot);
        }
        if live.told.elapsed() > Duration::from_millis(120) {
            live.told = Instant::now();
            (self.tell)(Event::Progress { id: live.id, bytes: live.done });
        }
        true
    }

    fn begin(&self, name: String, total: u64, agent: &str) -> io::Result<Incoming> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        std::fs::create_dir_all(&self.folder)?;
        // Con otro nombre hasta que esté entero: si se corta, no queda un archivo a medias que parezca bueno.
        let half = self.folder.join(format!("{name}.{id}.brisa"));
        let file = File::options().write(true).create_new(true).open(&half)?;
        (self.tell)(Event::Start { id, from: device(agent), path: self.folder.join(&name), total });
        let now = Instant::now();
        Ok(Incoming { id, half, file, name, total, done: 0, next: 1, at: now, told: now })
    }

    fn finish(&self, slot: &mut Upload) -> bool {
        let Upload::Live(live) = std::mem::replace(slot, Upload::Gone) else { return false };
        let Incoming { id, half, file, name, total, .. } = *live;
        drop(file);
        match land(&half, &self.folder, &name) {
            Ok(path) => {
                *slot = Upload::Done;
                (self.tell)(Event::Progress { id, bytes: total });
                (self.tell)(Event::End { id, path: Some(path) });
                true
            }
            Err(_) => {
                let _ = std::fs::remove_file(&half);
                (self.tell)(Event::End { id, path: None });
                false
            }
        }
    }

    fn abandon(&self, slot: &mut Upload) {
        if let Upload::Live(live) = std::mem::replace(slot, Upload::Gone) {
            let Incoming { id, half, file, .. } = *live;
            drop(file);
            let _ = std::fs::remove_file(half);
            (self.tell)(Event::End { id, path: None });
        }
    }

    /// Suelta lo cancelado y lo que dejó de llegar.
    fn sweep(&self, all: bool) {
        let slots: Vec<_> = self.uploads.lock().unwrap().values().cloned().collect();
        for slot in slots {
            let mut slot = slot.lock().unwrap();
            if let Upload::Live(live) = &*slot
                && (all || live.at.elapsed() > LOST || self.cancelled.lock().unwrap().remove(&live.id))
            {
                self.abandon(&mut slot);
            }
        }
    }
}

/// Le da su nombre, o el siguiente libre: "foto (2).jpg".
fn land(half: &Path, folder: &Path, name: &str) -> io::Result<PathBuf> {
    let (stem, end) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    for i in 1..1000 {
        let to = folder.join(if i == 1 { name.into() } else { format!("{stem} ({i}){end}") });
        // Reservar el nombre primero: así no se pisa uno que aparezca a la vez.
        match File::options().write(true).create_new(true).open(&to) {
            Ok(reserved) => {
                // Windows no deja reemplazar un archivo que sigue abierto.
                drop(reserved);
                std::fs::rename(half, &to).inspect_err(|_| drop(std::fs::remove_file(&to)))?;
                // La misma marca que ponen los navegadores: Windows avisa antes de abrir un programa que vino de fuera.
                #[cfg(windows)]
                let _ = std::fs::write(format!("{}:Zone.Identifier", to.display()), "[ZoneTransfer]\r\nZoneId=3\r\n");
                return Ok(to);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Compara la clave sin que el tiempo que tarda diga cuánto se acertó.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Un nombre que Windows acepta y que no puede salirse de la carpeta.
fn clean(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let ok: String = last.chars().filter(|c| !c.is_control() && !"<>:\"|?*".contains(*c) && !('\u{202a}'..='\u{202e}').contains(c) && !('\u{2066}'..='\u{2069}').contains(c)).collect();
    let ok = ok.trim_matches([' ', '.']);
    // Si es larguísimo se acorta por el centro: la extensión importa.
    let n = ok.chars().count();
    let ok: String = if n > 120 { ok.chars().take(90).chain(ok.chars().skip(n - 25)).collect() } else { ok.into() };
    let stem = ok.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")));
    match ok {
        ok if ok.is_empty() => "archivo".into(),
        ok if device => format!("_{ok}"),
        ok => ok,
    }
}

/// "iPhone · Safari", según lo que dice el navegador.
fn device(agent: &str) -> String {
    let pick = |all: &[(&str, &'static str)]| all.iter().find(|(mark, _)| agent.contains(mark)).map(|(_, name)| *name);
    let what = pick(&[("iPhone", "iPhone"), ("iPad", "iPad"), ("Android", "Android"), ("Macintosh", "Mac"), ("Windows", "Windows")]).unwrap_or("Teléfono");
    let with = pick(&[("CriOS", "Chrome"), ("FxiOS", "Firefox"), ("Firefox", "Firefox"), ("EdgiOS", "Edge"), ("SamsungBrowser", "Samsung"), ("Chrome", "Chrome"), ("Safari", "Safari")]);
    with.map_or(what.into(), |w| format!("{what}  ·  {w}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};

    fn start(name: &str) -> (Server, PathBuf, Receiver<Event>) {
        let folder = std::env::temp_dir().join(format!("brisa-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let (to, from) = channel();
        let to = Mutex::new(to);
        let s = Server::start([127, 0, 0, 1].into(), folder.clone(), move |e| drop(to.lock().unwrap().send(e))).unwrap();
        (s, folder, from)
    }

    fn talk(s: &Server, text: &[u8]) -> Vec<u8> {
        let mut c = TcpStream::connect(s.address).unwrap();
        c.write_all(text).unwrap();
        let _ = c.shutdown(Shutdown::Write);
        let mut out = Vec::new();
        let _ = c.read_to_end(&mut out);
        out
    }

    fn raw(s: &Server, key: &str, about: &str, body: &[u8]) -> Vec<u8> {
        let head = format!("POST /{key}/{about} HTTP/1.1\r\nUser-Agent: iPhone Safari\r\nContent-Length: {}\r\n\r\n", body.len());
        talk(s, &[head.as_bytes(), body].concat())
    }

    /// Lo que hace la página: estado y contenido ya abierto.
    fn ask(s: &Server, about: &str, plain: &[u8]) -> (u16, Vec<u8>) {
        let out = raw(s, &s.inner.key, about, &s.inner.secret.seal(about, plain).unwrap());
        let cut = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let status = std::str::from_utf8(&out[9..12]).unwrap().parse().unwrap();
        (status, s.inner.secret.open(&format!("respuesta {about}"), &out[cut + 4..]).unwrap_or_default())
    }

    fn missing(out: Vec<u8>) -> bool {
        out.starts_with(b"HTTP/1.1 404")
    }

    #[test]
    fn only_with_the_code() {
        let (s, folder, events) = start("clave");
        let key = s.inner.key.clone();
        assert!(missing(talk(&s, b"GET / HTTP/1.1\r\n\r\n")));
        assert!(missing(talk(&s, b"GET /otra/ HTTP/1.1\r\n\r\n")));
        let page = talk(&s, format!("GET /{key}/ HTTP/1.1\r\n\r\n").as_bytes());
        let page = String::from_utf8(page).unwrap();
        assert!(page.contains("<!DOCTYPE html>") && page.contains("chacha20poly1305") && !page.contains(&seal::hex(&s.inner.secret.0)));
        // Saber la dirección, que sí pasa por la red, no basta.
        let other = Secret([1; 16]);
        assert!(missing(raw(&s, &key, "lista", b"")));
        assert!(missing(raw(&s, &key, "lista", &other.seal("lista", b"").unwrap())));
        assert!(missing(raw(&s, &key, "subir?a/0", &other.seal("subir?a/0", br#"["a",1]"#).unwrap())));
        // Ni usar un mensaje bueno para otra cosa.
        assert!(missing(raw(&s, &key, "bajar?0/0", &s.inner.secret.seal("lista", b"").unwrap())));
        assert!(events.try_recv().is_err());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
    }

    #[test]
    fn a_file_arrives_and_never_replaces_another() {
        let (s, folder, events) = start("llega");
        for n in ["a", "b"] {
            assert_eq!(ask(&s, &format!("subir?{n}/0"), br#"["../..\\\\foto uno.jpg",5]"#).0, 200);
            assert_eq!(ask(&s, &format!("subir?{n}/1"), b"hol").0, 200);
            assert_eq!(ask(&s, &format!("subir?{n}/1"), b"hol").0, 200);
            assert_eq!(ask(&s, &format!("subir?{n}/2"), b"a!").0, 200);
        }
        // Repetir lo grabado de la red no crea nada.
        assert_eq!(ask(&s, "subir?a/0", br#"["foto uno.jpg",5]"#).0, 200);
        assert_eq!(std::fs::read(folder.join("foto uno.jpg")).unwrap(), b"hola!");
        assert_eq!(std::fs::read(folder.join("foto uno (2).jpg")).unwrap(), b"hola!");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        assert_eq!(events.recv().unwrap(), Event::Start { id: 1, from: "iPhone  ·  Safari".into(), path: folder.join("foto uno.jpg"), total: 5 });
    }

    #[test]
    fn what_is_cut_leaves_nothing() {
        let (s, folder, events) = start("corte");
        // Cancelado, con partes de más, fuera de orden, y al cerrar.
        ask(&s, "subir?a/0", br#"["a",500]"#);
        s.cancel(1);
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(ask(&s, "subir?a/1", b"tarde").0, 410);
        ask(&s, "subir?b/0", br#"["b",2]"#);
        assert_eq!(ask(&s, "subir?b/1", b"mucho").0, 410);
        ask(&s, "subir?c/0", br#"["c",9]"#);
        assert_eq!(ask(&s, "subir?c/2", b"salta").0, 410);
        ask(&s, "subir?d/0", br#"["d",9]"#);
        ask(&s, "subir?d/1", b"algo");
        drop(s);
        let ends = events.try_iter().filter(|e| matches!(e, Event::End { path: None, .. })).count();
        assert_eq!((ends, std::fs::read_dir(&folder).unwrap().count()), (4, 0));
    }

    #[test]
    fn only_the_chosen_files_go_out() {
        let (s, folder, _) = start("sale");
        let long: Vec<u8> = (0..PART + 10).map(|i| (i % 251) as u8).collect();
        std::fs::write(folder.join("nota.txt"), &long).unwrap();
        assert_eq!(ask(&s, "bajar?0/0", b"").0, 404);
        s.offer(folder.join("nota.txt"));
        assert_eq!(ask(&s, "lista", b"").1, format!(r#"[["nota.txt",{}]]"#, long.len()).as_bytes());
        assert!([ask(&s, "bajar?0/0", b"").1, ask(&s, "bajar?0/1", b"").1].concat() == long);
        assert_eq!(ask(&s, "bajar?1/0", b"").0, 404);
        assert_eq!(ask(&s, "bajar?../nota.txt/0", b"").0, 404);
    }

    /// Para probar la página con un navegador de verdad: `BRISA_ARCHIVO=foto.jpg cargo test a_mano -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn a_mano() {
        let (s, ..) = start("mano");
        s.offer(std::env::var_os("BRISA_ARCHIVO").unwrap().into());
        println!("{}", s.url());
        std::thread::sleep(Duration::from_secs(25));
    }

    #[test]
    fn it_stops_listening() {
        let (s, ..) = start("fin");
        let at = s.address;
        drop(s);
        std::thread::sleep(Duration::from_millis(100));
        assert!(TcpStream::connect(at).is_err());
    }

    #[test]
    fn names_are_safe() {
        for (from, to) in [("..", "archivo"), ("a/b\\c.txt", "c.txt"), ("con.txt", "_con.txt"), ("a:b?.png", "ab.png"), (" .x. ", "x"), ("foto\u{202e}gpj.exe", "fotogpj.exe")] {
            assert_eq!(clean(from), to);
        }
        assert!(clean(&format!("{}.jpeg", "ñ".repeat(400))).ends_with(".jpeg"));
    }
}
