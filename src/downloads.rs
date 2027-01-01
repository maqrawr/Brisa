//! Las descargas, deducidas de lo que pasa en las carpetas: los navegadores escriben un archivo provisional y le cambian el
//! nombre al terminar. Así se sabe cuánto ha bajado, no cuánto falta. Otras apps escriben el archivo directamente: ese se
//! anuncia cuando deja de crecer. Lo que llega del teléfono sí trae su tamaño, y se ve cuánto queda.

/// Un cambio en una carpeta. Los nombres llevan su ruta completa.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Seen(String),
    /// Apareció sin pasar por un archivo provisional, en la carpeta de descargas.
    Placed(String),
    Gone(String),
    Renamed(String, String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Active,
    Done,
}

/// Lo que se sabe de un archivo que manda el teléfono.
#[derive(Clone, Debug, PartialEq)]
pub struct Sender {
    pub id: u32,
    pub name: String,
    pub total: u64,
}

#[derive(Clone, Debug)]
pub struct Download {
    /// El archivo que hay ahora en la carpeta.
    pub file: String,
    pub state: State,
    pub bytes: u64,
    /// Por segundo.
    pub speed: f32,
    /// Segundos en este estado.
    pub age: f32,
    /// Solo en lo que llega del teléfono.
    pub sender: Option<Sender>,
    /// Los bytes la última vez que pasó el tiempo, para la velocidad.
    before: u64,
}

const PARTIAL: [&str; 5] = [".crdownload", ".part", ".opdownload", ".partial", ".download"];

/// El nombre sin la marca de provisional. `None` si no lo es.
fn partial(file: &str) -> Option<&str> {
    let lower = file.to_ascii_lowercase();
    PARTIAL.iter().find(|p| lower.ends_with(*p)).map(|p| &file[..file.len() - p.len()])
}

/// Solo el nombre, sin las carpetas.
pub fn short(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

impl Download {
    fn new(file: String, sender: Option<Sender>) -> Self {
        Self { file, state: State::Active, bytes: 0, speed: 0.0, age: 0.0, sender, before: 0 }
    }

    /// Lo que se enseña. Firefox añade ocho letras antes de la extensión y Chrome empieza sin nombre.
    pub fn title(&self) -> String {
        let file = short(&self.file);
        let Some(name) = partial(file).filter(|_| self.sender.is_none()) else { return file.into() };
        if ["unconfirmed ", "sin confirmar "].iter().any(|p| name.to_lowercase().starts_with(p)) {
            return "Descarga nueva".into();
        }
        let pieces: Vec<&str> = name.split('.').collect();
        let random = |p: &str| p.chars().count() == 8 && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '+');
        let firefox = file.to_ascii_lowercase().ends_with(".part");
        match pieces.as_slice() {
            // Las versiones nuevas solo dejan las ocho letras: el nombre se sabe al terminar.
            [mark] | [mark, _] if firefox && random(mark) => "Descarga nueva".into(),
            [start @ .., mark, end] if !start.is_empty() && firefox && random(mark) => format!("{}.{end}", start.join(".")),
            _ => name.into(),
        }
    }

    /// Cuánto lleva, de 0 a 1, y los segundos que faltan. Solo si se sabe el total.
    pub fn progress(&self) -> Option<(f32, Option<u64>)> {
        let total = self.sender.as_ref()?.total.max(1);
        let left = (self.speed >= 1000.0).then(|| (total.saturating_sub(self.bytes) as f32 / self.speed).ceil() as u64);
        Some(((self.bytes as f64 / total as f64).min(1.0) as f32, left))
    }
}

/// Un archivo que apareció entero o que se está copiando.
struct Pending {
    file: String,
    bytes: u64,
    /// Segundos sin crecer.
    still: f32,
    age: f32,
}

#[derive(Default)]
pub struct List {
    pub items: Vec<Download>,
    pending: Vec<Pending>,
}

const KEPT: usize = 3;
/// Si aparecen más archivos a la vez es una copia o un comprimido, no una descarga.
const TOGETHER: usize = 3;

impl List {
    /// No queda nada que mirar.
    pub fn idle(&self) -> bool {
        self.items.is_empty() && self.pending.is_empty()
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.pending.clear();
    }

    pub fn change(&mut self, c: Change) {
        match c {
            Change::Seen(file) => {
                if partial(&file).is_some() && !self.items.iter().any(|d| d.file == file) {
                    self.start(file);
                }
            }
            Change::Placed(file) if partial(&file).is_some() => self.change(Change::Seen(file)),
            Change::Placed(file) => {
                if !self.items.iter().any(|d| d.file == file) && !self.pending.iter().any(|p| p.file == file) {
                    self.pending.push(Pending { file, bytes: 0, still: 0.0, age: 0.0 });
                }
            }
            Change::Gone(file) => {
                // Lo del teléfono se quita solo: al darle su nombre, Windows avisa de que "desaparece" el hueco que se le guardó.
                self.items.retain(|d| d.file != file || d.sender.is_some());
                self.pending.retain(|p| p.file != file);
            }
            Change::Renamed(from, to) => {
                self.pending.retain(|p| p.file != to);
                if let Some(p) = self.pending.iter_mut().find(|p| p.file == from) {
                    p.file = to;
                    return;
                }
                let known = self.items.iter().position(|d| d.file == from);
                match (known, partial(&to).is_some()) {
                    (None, true) => self.start(to),
                    (None, false) if partial(&from).is_some() => {
                        self.start(from);
                        self.finish(self.items.len() - 1, to);
                    }
                    (None, false) => {}
                    (Some(i), true) => self.items[i].file = to,
                    (Some(i), false) if self.items[i].state == State::Active => self.finish(i, to),
                    // Una ya terminada a la que se le cambia el nombre.
                    (Some(i), false) => self.items[i].file = to,
                }
            }
        }
        self.trim();
    }

    fn trim(&mut self) {
        while self.items.len() > KEPT {
            let old = self.items.iter().position(|d| d.state == State::Done).unwrap_or(0);
            self.items.remove(old);
        }
    }

    fn start(&mut self, file: String) {
        self.items.push(Download::new(file, None));
    }

    fn finish(&mut self, i: usize, to: String) {
        let from = self.items[i].file.clone();
        self.items.retain(|d| d.file != to);
        let Some(d) = self.items.iter_mut().find(|d| d.file == from) else { return };
        (d.file, d.state, d.age, d.speed) = (to, State::Done, 0.0, 0.0);
    }

    /// El teléfono empieza a mandar algo que quedará en `file`.
    pub fn receive(&mut self, file: String, sender: Sender) {
        self.items.push(Download::new(file, Some(sender)));
        self.trim();
    }

    pub fn received(&mut self, id: u32, bytes: u64) {
        if let Some(d) = self.items.iter_mut().find(|d| d.sender.as_ref().is_some_and(|s| s.id == id)) {
            d.bytes = bytes;
        }
    }

    /// Terminó, con el nombre que le tocó; sin nombre, se canceló o falló.
    pub fn landed(&mut self, id: u32, file: Option<String>) {
        let Some(i) = self.items.iter().position(|d| d.sender.as_ref().is_some_and(|s| s.id == id)) else { return };
        match file {
            Some(file) => {
                self.pending.retain(|p| p.file != file);
                let d = &mut self.items[i];
                (d.file, d.state, d.age, d.speed) = (file, State::Done, 0.0, 0.0);
            }
            None => drop(self.items.remove(i)),
        }
    }

    /// Pasa el tiempo. `size` mira cuánto ocupa un archivo; `None` si ya no está. `hold`: el ratón está encima y nada se va.
    pub fn tick(&mut self, dt: f32, keep: f32, hold: bool, size: impl Fn(&str) -> Option<u64>) {
        self.items.retain_mut(|d| {
            let arriving = d.sender.is_some() && d.state == State::Active;
            if !arriving {
                let Some(bytes) = size(&d.file) else { return false };
                d.bytes = bytes;
            }
            if d.state == State::Active && dt > 0.0 {
                // El primer segundo de un archivo ya empezado no dice nada de la velocidad.
                if d.age > 0.0 || arriving {
                    let now = d.bytes.saturating_sub(d.before) as f32 / dt;
                    d.speed += (now - d.speed) * if d.speed == 0.0 { 1.0 } else { 0.4 };
                }
                d.before = d.bytes;
            }
            if !(hold && d.state == State::Done) {
                d.age += dt;
            }
            d.state == State::Active || d.age < keep
        });
        if self.pending.len() > TOGETHER {
            self.pending.clear();
        }
        let mut ready = Vec::new();
        self.pending.retain_mut(|p| {
            let Some(bytes) = size(&p.file) else { return false };
            p.still = if bytes == p.bytes { p.still + dt } else { 0.0 };
            (p.bytes, p.age) = (bytes, p.age + dt);
            if bytes > 0 && p.still >= 1.0 {
                ready.push((std::mem::take(&mut p.file), bytes));
                return false;
            }
            // Firefox deja un archivo vacío mientras baja a otro: si nunca crece, se olvida.
            bytes > 0 || p.age < 30.0
        });
        for (file, bytes) in ready {
            if !self.items.iter().any(|d| d.file == file) {
                let mut d = Download::new(file, None);
                (d.state, d.bytes) = (State::Done, bytes);
                self.items.push(d);
            }
        }
        self.trim();
    }
}

pub fn size(bytes: u64) -> String {
    let b = bytes as f64;
    match b {
        b if b >= 1e9 => format!("{:.2} GB", b / 1e9),
        b if b >= 1e6 => format!("{:.1} MB", b / 1e6),
        b if b >= 1e3 => format!("{:.0} KB", b / 1e3),
        _ => format!("{bytes} B"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(l: &mut List, s: &str) {
        l.change(Change::Seen(s.into()));
    }
    fn renamed(l: &mut List, a: &str, b: &str) {
        l.change(Change::Renamed(a.into(), b.into()));
    }

    #[test]
    fn chrome_from_start_to_end() {
        let mut l = List::default();
        seen(&mut l, "Sin confirmar 4312.crdownload");
        assert_eq!(l.items[0].title(), "Descarga nueva");
        renamed(&mut l, "Sin confirmar 4312.crdownload", "fotos.zip.crdownload");
        assert_eq!(l.items[0].title(), "fotos.zip");
        l.tick(1.0, 8.0, false, |_| Some(1_000_000));
        l.tick(1.0, 8.0, false, |_| Some(3_000_000));
        assert_eq!(l.items[0].speed, 2_000_000.0);
        renamed(&mut l, "fotos.zip.crdownload", "fotos.zip");
        assert_eq!((l.items.len(), l.items[0].state), (1, State::Done));
        l.tick(5.0, 8.0, false, |_| Some(3_000_000));
        l.tick(5.0, 8.0, true, |_| Some(3_000_000));
        assert_eq!(l.items.len(), 1);
        l.tick(5.0, 8.0, false, |_| Some(3_000_000));
        assert!(l.items.is_empty());
    }

    #[test]
    fn firefox_leaves_an_empty_file_first() {
        let mut l = List::default();
        seen(&mut l, "tarea.final.pdf");
        seen(&mut l, "tarea.final.aB3_xYz9.pdf.part");
        assert_eq!(l.items[0].title(), "tarea.final.pdf");
        l.change(Change::Gone("tarea.final.pdf".into()));
        renamed(&mut l, "tarea.final.aB3_xYz9.pdf.part", "tarea.final.pdf");
        assert_eq!((l.items[0].title().as_str(), l.items[0].state), ("tarea.final.pdf", State::Done));
    }

    #[test]
    fn other_files_are_not_downloads() {
        let mut l = List::default();
        seen(&mut l, "copiado.txt");
        renamed(&mut l, "a.txt", "b.txt");
        assert!(l.items.is_empty());
        seen(&mut l, "x.zip.crdownload");
        l.change(Change::Gone("x.zip.crdownload".into()));
        assert!(l.items.is_empty());
        (0..9).for_each(|i| seen(&mut l, &format!("{i}.zip.crdownload")));
        assert_eq!(l.items.len(), KEPT);
    }

    #[test]
    fn files_written_directly_are_announced_when_they_stop_growing() {
        let mut l = List::default();
        l.change(Change::Placed("C:\\D\\foto.png".into()));
        assert!(!l.idle());
        l.tick(1.0, 8.0, false, |_| Some(10));
        l.tick(1.0, 8.0, false, |_| Some(90));
        assert!(l.items.is_empty());
        l.tick(1.0, 8.0, false, |_| Some(90));
        assert_eq!((l.items[0].title().as_str(), l.items[0].state, l.items[0].bytes), ("foto.png", State::Done, 90));
        // Un comprimido que se abre deja muchos a la vez.
        let mut l = List::default();
        (0..9).for_each(|i| l.change(Change::Placed(format!("{i}.txt"))));
        (0..4).for_each(|_| l.tick(1.0, 8.0, false, |_| Some(5)));
        assert!(l.idle());
    }

    #[test]
    fn the_empty_file_of_firefox_is_not_announced_twice() {
        let mut l = List::default();
        l.change(Change::Placed("C:\\D\\tarea.pdf".into()));
        l.change(Change::Placed("C:\\D\\aB3_xYz9.pdf.part".into()));
        assert_eq!(l.items[0].title(), "Descarga nueva");
        l.tick(1.0, 8.0, false, |f| Some(if f.ends_with(".part") { 500 } else { 0 }));
        l.change(Change::Gone("C:\\D\\tarea.pdf".into()));
        renamed(&mut l, "C:\\D\\aB3_xYz9.pdf.part", "C:\\D\\tarea.pdf");
        (0..3).for_each(|_| l.tick(1.0, 8.0, false, |_| Some(500)));
        assert_eq!((l.items.len(), l.items[0].title().as_str()), (1, "tarea.pdf"));
    }

    #[test]
    fn what_the_phone_sends_knows_how_much_is_left() {
        let mut l = List::default();
        l.receive("C:\\D\\a.jpg".into(), Sender { id: 7, name: "iPhone".into(), total: 4_000_000 });
        l.received(7, 1_000_000);
        l.tick(1.0, 8.0, false, |_| None);
        assert_eq!(l.items[0].progress(), Some((0.25, Some(3))));
        l.landed(7, Some("C:\\D\\a (2).jpg".into()));
        assert_eq!((l.items[0].title().as_str(), l.items[0].state), ("a (2).jpg", State::Done));
        l.receive("b".into(), Sender { id: 8, name: "iPhone".into(), total: 0 });
        l.landed(8, None);
        assert_eq!(l.items.len(), 1);
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!([size(12), size(24_300), size(240_000_000), size(2_350_000_000)], ["12 B", "24 KB", "240.0 MB", "2.35 GB"]);
    }
}
