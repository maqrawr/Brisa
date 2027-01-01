//! La ventana del botón de inicio: apps fijadas y carpetas, la lista de todas, y un modo para ordenarlas.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameDisplay};
use windows::core::PWSTR;

use super::apps::{self, Installed};
use super::draw::{Align, Canvas, Color, Font, grow, rect};
use super::quick::Does;
use super::ui::{Icon, Look, Ui, draw_icon, inside, mix};
use super::{Action, Shared, files, pictures};
use crate::anim::Spring;
use crate::config::{Config, Quick};
use crate::gifs::Picture;
use crate::search;
use crate::start::{self, Item, Pin};

const M: f32 = super::panel::MARGIN;
const PAD: f32 = 20.0;
const FIELD: f32 = 44.0;
const TOP: f32 = 16.0 + FIELD;
const HEAD: f32 = 48.0;
const FOOT: f32 = 54.0;
const CELL: f32 = 140.0;
const ROWS: usize = 3;
const TILE: f32 = 98.0;
/// Filas de la lista de todas las apps.
const LINE: f32 = 44.0;
/// Dentro de una carpeta.
const INNER: (f32, f32) = (112.0, 104.0);
const INNER_ROWS: usize = 3;
const DRAGGING: u32 = 70;
const MOVED: f32 = 6.0;

struct Drag {
    /// La posición, en la cuadrícula o dentro de la carpeta abierta.
    index: usize,
    inner: bool,
    from: (f32, f32),
    moving: bool,
}

pub struct Start {
    /// `None`: es la primera vez y aún se están leyendo las apps.
    pub items: Option<Vec<Item>>,
    pub apps: Option<Arc<Vec<Installed>>>,
    query: String,
    picked: usize,
    /// Se está usando el teclado: solo entonces se marca lo elegido.
    keys: bool,
    scroll: Spring,
    list: bool,
    edit: bool,
    folder: Option<usize>,
    /// 0 = la carpeta es su cuadrito, 1 = abierta.
    unfold: Spring,
    born: D2D_RECT_F,
    inner_scroll: Spring,
    naming: bool,
    drag: Option<Drag>,
    /// Dónde se ve cada elemento: al moverlos se deslizan.
    spots: HashMap<String, (Spring, Spring)>,
    columns: usize,
    me: String,
    face: Option<Picture>,
}

fn id_of(i: &Item) -> String {
    let first = i.apps().first().map_or("", |p| &p.key);
    if i.is_folder() { format!("carpeta {first}") } else { first.into() }
}

fn user_name() -> String {
    let mut buf = [0u16; 128];
    let mut n = buf.len() as u32;
    let full = unsafe { GetUserNameExW(NameDisplay, Some(PWSTR(buf.as_mut_ptr())), &mut n) };
    let full = if full { String::from_utf16_lossy(&buf[..(n as usize).min(buf.len())]) } else { String::new() };
    let full = full.trim_matches(['\0', ' ']);
    if full.is_empty() { std::env::var("USERNAME").unwrap_or_default() } else { full.into() }
}

/// La foto de la cuenta. Si en la PC hay fotos de varias personas no se adivina cuál es: sale la inicial.
fn user_face() -> Option<Picture> {
    let root = PathBuf::from(std::env::var_os("PUBLIC")?).join("AccountPictures");
    let folders = std::fs::read_dir(root).ok()?.flatten().filter(|e| e.path().is_dir());
    let mut found = folders.filter_map(|f| {
        let all: Vec<_> = std::fs::read_dir(f.path()).ok()?.flatten().map(|e| e.path()).collect();
        all.into_iter().find(|p| p.to_string_lossy().contains("Image96"))
    });
    let one = found.next()?;
    if found.next().is_some() {
        return None;
    }
    pictures::decode(&std::fs::read(one).ok()?, 64, 64)
}

impl Start {
    pub fn new(items: Option<Vec<Item>>, apps: Option<Arc<Vec<Installed>>>, c: &Config) -> Self {
        let shown = c.start_user;
        Self {
            items,
            apps,
            query: String::new(),
            picked: 0,
            keys: false,
            scroll: Spring::new(0.0, 420.0, 1.0),
            list: c.start_list,
            edit: false,
            folder: None,
            unfold: Spring::new(0.0, 420.0, 0.86),
            born: rect(0.0, 0.0, 1.0, 1.0),
            inner_scroll: Spring::new(0.0, 420.0, 1.0),
            naming: false,
            drag: None,
            spots: HashMap::new(),
            columns: c.start_columns as usize,
            me: if shown { user_name() } else { String::new() },
            face: if shown { user_face() } else { None },
        }
    }

    pub fn size(&self) -> (f32, f32) {
        (CELL * self.columns as f32 + PAD * 2.0, TOP + HEAD + CELL * ROWS as f32 + FOOT)
    }

    fn springs(&mut self) -> impl Iterator<Item = &mut Spring> {
        [&mut self.scroll, &mut self.unfold, &mut self.inner_scroll].into_iter().chain(self.spots.values_mut().flat_map(|(x, y)| [x, y]))
    }

    pub fn advance(&mut self, dt: f32, animate: bool) -> bool {
        let mut any = false;
        for s in self.springs().filter(|s| !s.settled()) {
            if !animate {
                s.snap();
            }
            s.step(dt);
            any = true;
        }
        if self.unfold.target == 0.0 && self.unfold.value < 0.02 && self.folder.is_some() {
            self.unfold.snap();
            (self.folder, self.naming) = (None, false);
            any = true;
        }
        any
    }

    pub fn restless(&self) -> bool {
        let still = |s: &Spring| s.settled();
        !(still(&self.scroll) && still(&self.unfold) && still(&self.inner_scroll) && self.spots.values().all(|(x, y)| still(x) && still(y)))
    }

    fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// Está abierta y no se está cerrando.
    fn opened(&self) -> Option<usize> {
        self.folder.filter(|_| self.unfold.target > 0.0)
    }

    /// Un paso atrás. `false`: ya no queda ninguno, toca cerrar.
    pub fn back(&mut self) -> bool {
        self.drag = None;
        if std::mem::take(&mut self.naming) {
        } else if self.opened().is_some() {
            self.unfold.target = 0.0;
        } else if !self.query.is_empty() {
            self.query.clear();
            self.rewind();
        } else if std::mem::take(&mut self.edit) {
        } else {
            return false;
        }
        true
    }

    fn rewind(&mut self) {
        (self.picked, self.keys) = (0, false);
        self.scroll.target = 0.0;
        self.scroll.snap();
    }

    fn save(&self) -> Option<Action> {
        self.items.clone().map(Action::SaveStart)
    }

    /// Las apps de la lista, o las que coinciden con lo escrito.
    fn listed(&self) -> Vec<Installed> {
        let Some(all) = &self.apps else { return vec![] };
        if self.searching() { search::best(all, &self.query, |a| &a.name, 60).into_iter().cloned().collect() } else { all.to_vec() }
    }

    pub fn character(&mut self, c: char) -> Option<Action> {
        if self.naming {
            let Some(Item::Folder { folder, .. }) = self.folder.and_then(|f| self.items.as_mut()?.get_mut(f)) else { return None };
            match c {
                '\r' => {
                    if folder.trim().is_empty() {
                        *folder = "Carpeta".into();
                    }
                    self.naming = false;
                }
                '\u{8}' => drop(folder.pop()),
                '\u{7f}' => folder.clear(),
                c if !c.is_control() && folder.chars().count() < 24 => folder.push(c),
                _ => return None,
            }
            return self.save();
        }
        match c {
            '\r' => {
                if self.searching() || self.list {
                    return self.listed().get(self.picked).map(|a| Action::Launch(a.key.clone()));
                }
                let items = self.items.as_ref()?;
                if let Some(f) = self.opened() {
                    return items.get(f)?.apps().get(self.picked).map(|p| Action::Launch(p.key.clone()));
                }
                match items.get(self.picked).filter(|_| self.keys)? {
                    Item::App(p) => return Some(Action::Launch(p.key.clone())),
                    Item::Folder { .. } => {
                        let i = self.picked;
                        let (x, y) = self.home(i);
                        self.open_folder(i, rect(x, y, TILE, TILE));
                    }
                }
                return None;
            }
            '\u{8}' => drop(self.query.pop()),
            '\u{7f}' => self.query.clear(),
            c if !c.is_control() && self.query.chars().count() < 60 => self.query.push(c),
            _ => return None,
        }
        // Escribir siempre busca, se esté donde se esté.
        self.edit = false;
        if self.folder.is_some() {
            self.unfold.target = 0.0;
        }
        self.rewind();
        None
    }

    pub fn arrow(&mut self, down: bool, line: bool) {
        let listing = self.searching() || self.list;
        let (count, across, tall, seen) = if listing {
            (self.listed().len(), self.list_columns(), LINE, (CELL * ROWS as f32 / LINE) as usize)
        } else if let Some(f) = self.opened() {
            (self.items.as_ref().and_then(|i| i.get(f)).map_or(0, |i| i.apps().len()), self.inner_columns(), INNER.1, INNER_ROWS)
        } else {
            (self.items.as_ref().map_or(0, Vec::len), self.columns, CELL, ROWS)
        };
        let last = count.saturating_sub(1);
        let by = if line { across } else { 1 };
        // En la búsqueda lo primero ya está elegido; en lo demás, la primera flecha solo enseña dónde se está.
        if self.keys || self.searching() {
            self.picked = if down { (self.picked + by).min(last) } else { self.picked.saturating_sub(by) };
        }
        self.keys = true;
        let row = (self.picked / across) as f32 * tall;
        let scroll = if !listing && self.opened().is_some() { &mut self.inner_scroll } else { &mut self.scroll };
        scroll.target = scroll.target.clamp((row - tall * (seen - 1) as f32).max(0.0), row);
    }

    fn list_columns(&self) -> usize {
        if self.columns > 4 { 3 } else { 2 }
    }

    fn inner_columns(&self) -> usize {
        self.columns.clamp(3, 4)
    }

    /// La esquina del cuadrito `i`, sin contar el desplazamiento.
    fn home(&self, i: usize) -> (f32, f32) {
        let (col, row) = (i % self.columns, i / self.columns);
        (M + PAD + CELL * col as f32 + (CELL - TILE) / 2.0, M + TOP + HEAD + CELL * row as f32 + 6.0)
    }

    fn open_folder(&mut self, i: usize, from: D2D_RECT_F) {
        (self.folder, self.born, self.picked, self.keys, self.naming) = (Some(i), from, 0, false, false);
        self.unfold.value = 0.0;
        self.unfold.target = 1.0;
        self.inner_scroll.target = 0.0;
        self.inner_scroll.snap();
    }

    pub fn draw(&mut self, ui: &Ui, shared: &Shared, actions: &mut Vec<Action>) {
        let (w, h) = self.size();
        let mut changed = false;
        // Con una carpeta abierta, lo de detrás no responde.
        let none = Cell::new(0);
        let calm = Ui { c: ui.c, look: ui.look, input: Default::default(), held: &none };
        let back = if self.folder.is_some() { &calm } else { ui };

        self.search_field(back, w);
        let title = if self.searching() { "Resultados" } else if self.list { "Todas las apps" } else if self.edit { "Arrastra para ordenar o juntar" } else { "Fijadas" };
        let y = M + TOP;
        ui.text(title, Font::Label, M + PAD + 4.0, y - 3.0, 260.0, HEAD, ui.look.text);
        ui.c.fill(rect(M + PAD, y + HEAD - 5.0, w - PAD * 2.0, 1.0), 0.0, ui.look.edge);
        self.header(back, w, y + HEAD / 2.0 - 3.0, actions);

        let view = rect(M + 6.0, M + TOP + HEAD - 2.0, w - 12.0, CELL * ROWS as f32 + 2.0);
        if self.searching() || self.list {
            self.all(back, view, &mut changed, actions);
        } else {
            self.pinned(back, view, shared, &mut changed, actions);
        }
        self.foot(back, w, M + h - FOOT, actions);
        if self.folder.is_some() {
            self.inside(ui, w, h, shared, &mut changed, actions);
        }
        if changed {
            actions.extend(self.save());
        }
    }

    fn search_field(&self, ui: &Ui, w: f32) {
        let (c, look) = (ui.c, ui.look);
        let r = rect(M + 16.0, M + 16.0, w - 32.0, FIELD);
        c.fill(r, FIELD / 2.0, look.pill);
        c.outline(grow(r, -0.5), FIELD / 2.0 - 0.5, 1.0, look.edge);
        let middle = (r.top + r.bottom) / 2.0;
        draw_icon(c, Icon::Search, r.left + 24.0, middle, 16.0, look.text);
        let left = r.left + 44.0;
        let field = rect(left, r.top, r.right - left - 16.0, FIELD);
        if self.query.is_empty() {
            c.text("Buscar apps", Font::Body, Align::Left, field, look.soft);
        } else {
            c.text(&self.query, Font::Body, Align::Left, field, look.text);
            c.fill(rect(left + c.text_width(&self.query, Font::Body).min(w - 110.0) + 1.0, middle - 9.0, 1.5, 18.0), 0.7, look.text);
        }
    }

    fn header(&mut self, ui: &Ui, w: f32, y: f32, actions: &mut Vec<Action>) {
        let (c, look) = (ui.c, ui.look);
        let mut right = M + w - PAD - 14.0;
        if ui.icon_button(Icon::More, right, y, 30.0) {
            actions.push(Action::StartSettings);
        }
        if self.searching() {
            return;
        }
        right -= 34.0;
        if !self.list {
            if self.edit {
                let r = rect(right - 44.0, y - 14.0, 58.0, 28.0);
                c.fill(r, 14.0, if ui.over(r) { look.text } else { look.text.alpha(0.86) });
                c.text("Listo", Font::Label, Align::Center, r, if look.dark { Color(0.05, 0.05, 0.07, 1.0) } else { Color(1.0, 1.0, 1.0, 1.0) });
                if ui.clicked(r) {
                    self.edit = false;
                }
                return;
            }
            if ui.icon_button(Icon::Pencil, right, y, 30.0) {
                (self.edit, self.keys) = (true, false);
            }
            right -= 20.0;
        } else {
            right += 14.0;
        }
        let label = if self.list { "Fijadas" } else { "Lista" };
        let wide = c.text_width(label, Font::Label) + 42.0;
        let r = rect(right - wide, y - 15.0, wide, 30.0);
        if ui.over(r) {
            c.fill(r, 15.0, look.hover);
        }
        draw_icon(c, if self.list { Icon::Grid } else { Icon::List }, r.left + 17.0, y, 13.0, look.text);
        ui.text(label, Font::Label, r.left + 31.0, r.top, wide, 30.0, look.text);
        if ui.clicked(r) {
            self.list ^= true;
            self.rewind();
        }
    }

    fn foot(&self, ui: &Ui, w: f32, top: f32, actions: &mut Vec<Action>) {
        let (c, look) = (ui.c, ui.look);
        c.fill(rect(M + PAD, top, w - PAD * 2.0, 1.0), 0.0, look.edge);
        let y = top + FOOT / 2.0;
        if !self.me.is_empty() {
            let r = rect(M + PAD + 2.0, y - 14.0, 28.0, 28.0);
            match self.face.as_ref().and_then(|f| c.cached("mi foto", || Some(f.clone()))) {
                Some(b) => c.image_rounded(&b, r, 14.0, 1.0),
                None => {
                    c.disc(r.left + 14.0, y, 14.0, look.hover);
                    let letter: String = self.me.chars().take(1).flat_map(char::to_uppercase).collect();
                    c.text(&letter, Font::Label, Align::Center, r, look.text);
                }
            }
            ui.text(&self.me, Font::Label, r.right + 10.0, top, w - 300.0, FOOT, look.text);
        }
        let downloads = files::downloads_folder().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "explorer.exe".into());
        let doors = [
            (Icon::Power, Action::Quick(Quick::Power)),
            (Icon::Gear, Action::Do(Does::Settings)),
            (Icon::Download, Action::Launch(downloads)),
            // La carpeta personal se abre con el explorador predeterminado, sea el de Windows u otro.
            (Icon::Folder, Action::Launch(home)),
            (Icon::Start, Action::WindowsStart),
        ];
        for (i, (icon, action)) in doors.into_iter().enumerate() {
            if ui.icon_button(icon, M + w - PAD - 14.0 - 40.0 * i as f32, y, 34.0) {
                actions.push(action);
            }
        }
    }

    fn all(&mut self, ui: &Ui, view: D2D_RECT_F, changed: &mut bool, actions: &mut Vec<Action>) {
        let (c, look) = (ui.c, ui.look);
        let list = self.listed();
        if list.is_empty() {
            c.text(if self.apps.is_none() { "Cargando tus apps…" } else { "No encontré esa app." }, Font::Body, Align::Center, view, look.soft);
            return;
        }
        let across = self.list_columns();
        let rows = list.len().div_ceil(across) as f32;
        wheel(ui, &mut self.scroll, view, rows * LINE, LINE * 2.0);
        let wide = (view.right - view.left - (PAD - 6.0) * 2.0) / across as f32;
        let mut pin = None;
        c.clip(view, || {
            for (i, a) in list.iter().enumerate() {
                let y = view.top + (i / across) as f32 * LINE - self.scroll.value;
                if y + LINE < view.top || y > view.bottom {
                    continue;
                }
                let r = rect(view.left + PAD - 6.0 + wide * (i % across) as f32, y, wide, LINE);
                let over = ui.over(r) && inside(view, ui.input.at);
                if over || i == self.picked && (self.keys || self.searching()) {
                    c.fill(grow(r, -2.0), 12.0, look.hover);
                }
                picture(c, &look, &a.key, &a.name, rect(r.left + 10.0, y + 8.0, 28.0, 28.0), 1.0);
                ui.text(&a.name, Font::Body, r.left + 48.0, y, wide - 86.0, LINE, look.text);
                let pinned = self.items.as_ref().is_some_and(|l| start::has(l, &a.key));
                let button = rect(r.right - 36.0, y + 8.0, 28.0, 28.0);
                let on = over && ui.over(button);
                if over || pinned {
                    if on {
                        c.fill(button, 9.0, look.hover);
                    }
                    draw_icon(c, Icon::Pin(pinned), r.right - 22.0, y + 22.0, 14.0, if pinned || on { look.text } else { look.soft });
                }
                if over && ui.input.pressed {
                    if on { pin = Some(Pin { name: a.name.clone(), key: a.key.clone() }) } else { actions.push(Action::Launch(a.key.clone())) }
                }
            }
        });
        if let (Some(p), Some(items)) = (pin, &mut self.items) {
            start::toggle(items, p);
            *changed = true;
        }
        thumb(ui, view, self.scroll.value, rows * LINE);
    }

    fn pinned(&mut self, ui: &Ui, view: D2D_RECT_F, shared: &Shared, changed: &mut bool, actions: &mut Vec<Action>) {
        let (c, look) = (ui.c, ui.look);
        let Some(mut items) = self.items.take() else {
            return c.text("Ordenando tus apps…", Font::Body, Align::Center, view, look.soft);
        };
        if items.is_empty() {
            c.text("Abre la lista y fija aquí lo que más usas.", Font::Body, Align::Center, view, look.soft);
        }
        let rows = items.len().div_ceil(self.columns) as f32;
        wheel(ui, &mut self.scroll, view, rows * CELL, CELL);
        let at = ui.input.at;
        self.pull(ui, false);
        let scroll = self.scroll.value;
        // Lo que pasaría al soltar aquí.
        let drop = self.drag.as_ref().filter(|d| d.moving && !d.inner).and_then(|d| {
            let (x, y) = at?;
            let (gx, gy) = (x - M - PAD, y - view.top - 2.0 + scroll);
            let col = (gx / CELL).floor().clamp(0.0, self.columns as f32 - 1.0);
            let k = (gy / CELL).floor().max(0.0) as usize * self.columns + col as usize;
            let side = gx / CELL - col;
            let joins = (0.24..0.76).contains(&side) && k < items.len() && k != d.index && !items[d.index].is_folder();
            Some((d.index, if joins { k } else { (k + usize::from(side > 0.5)).min(items.len()) }, joins))
        });
        if self.drag.as_ref().is_some_and(|d| !d.inner) && ui.held.get() == 0 {
            let d = self.drag.take();
            match drop {
                Some((from, onto, true)) => drop_join(&mut items, from, onto),
                Some((from, to, false)) => start::shift(&mut items, from, if from < to { to - 1 } else { to }),
                // No se movió: era un clic.
                None => {
                    if let Some(i) = d.map(|d| d.index).filter(|i| items[*i].is_folder()) {
                        let (x, y) = self.home(i);
                        self.open_folder(i, rect(x, y - scroll, TILE, TILE));
                    }
                }
            }
            *changed |= drop.is_some();
        }
        let ids: Vec<String> = items.iter().map(id_of).collect();
        self.spots.retain(|k, _| ids.contains(k));
        for (i, id) in ids.iter().enumerate() {
            let (x, y) = self.home(i);
            let s = self.spots.entry(id.clone()).or_insert_with(|| (Spring::new(x, 380.0, 0.85), Spring::new(y, 380.0, 0.85)));
            (s.0.target, s.1.target) = (x, y);
            if !shared.animate {
                s.0.snap();
                s.1.snap();
            }
        }
        let lifted = self.drag.as_ref().filter(|d| d.moving && !d.inner).map(|d| d.index);
        let (mut open, mut gone, mut grab) = (None, None, None);
        c.clip(view, || {
            for (i, item) in items.iter().enumerate() {
                let (x, y) = self.spots.get(&ids[i]).map_or(self.home(i), |s| (s.0.value, s.1.value));
                let tile = rect(x, y - scroll, TILE, TILE);
                if tile.bottom + 40.0 < view.top || tile.top > view.bottom || lifted == Some(i) || (self.folder == Some(i) && self.unfold.value > 0.05) {
                    continue;
                }
                let whole = D2D_RECT_F { bottom: tile.bottom + 30.0, ..tile };
                let over = ui.over(whole) && inside(view, at);
                let target = drop.is_some_and(|(_, k, joins)| joins && k == i) || (self.keys && self.picked == i && self.folder.is_none());
                let hit = tile_of(ui, item, tile, over, target, self.edit, shared.config.start_names);
                if !self.edit && over && ui.input.right {
                    self.edit = true;
                }
                if !(over && ui.input.pressed) {
                    continue;
                }
                match hit {
                    Hit::Badge => gone = Some(i),
                    _ if self.edit => grab = Some(i),
                    Hit::App(key) => actions.push(Action::Launch(key)),
                    Hit::Folder => open = Some((i, tile)),
                }
            }
            if let Some((_, k, false)) = drop {
                let (x, y) = self.home(k);
                // Al final de una fila, la marca va detrás del último y no al principio de la siguiente.
                let (x, y) = if k > 0 && k.is_multiple_of(self.columns) && at.is_some_and(|(px, _)| px > M + PAD + CELL * self.columns as f32 / 2.0) { let (px, py) = self.home(k - 1); (px + CELL, py) } else { (x, y) };
                c.fill(rect(x - (CELL - TILE) / 2.0 - 1.5, y - scroll + 6.0, 3.0, TILE - 12.0), 1.5, look.text);
            }
        });
        if let (Some(i), Some((x, y))) = (lifted, at) {
            let item = &items[i];
            tile_of(&Ui { c, look, input: Default::default(), held: ui.held }, item, rect(x - TILE / 2.0, y - TILE / 2.0, TILE, TILE), true, false, false, false);
        }
        if let Some(i) = gone {
            match &items[i] {
                // Quitar una carpeta no pierde sus apps: quedan sueltas.
                Item::Folder { .. } => start::dissolve(&mut items, i),
                Item::App(_) => drop_at(&mut items, i),
            }
            *changed = true;
        }
        if let (Some(i), Some(from)) = (grab, at) {
            ui.held.set(DRAGGING);
            self.drag = Some(Drag { index: i, inner: false, from, moving: false });
        }
        if let Some((i, from)) = open {
            self.open_folder(i, from);
        }
        thumb(ui, view, scroll, rows * CELL);
        self.items = Some(items);
    }

    fn pull(&mut self, ui: &Ui, inner: bool) {
        if let (Some(d), Some((x, y))) = (self.drag.as_mut().filter(|d| d.inner == inner), ui.input.at) {
            d.moving |= (x - d.from.0).hypot(y - d.from.1) > MOVED;
        }
    }

    /// La carpeta abierta, encima de todo.
    fn inside(&mut self, ui: &Ui, w: f32, h: f32, shared: &Shared, changed: &mut bool, actions: &mut Vec<Action>) {
        let (c, look) = (ui.c, ui.look);
        let Some(f) = self.folder else { return };
        let Some(mut items) = self.items.take() else { return };
        let Some(Item::Folder { folder, apps }) = items.get_mut(f) else {
            self.items = Some(items);
            (self.folder, self.naming) = (None, false);
            return;
        };
        let k = self.unfold.value.clamp(0.0, 1.06);
        let across = self.inner_columns();
        let rows = apps.len().div_ceil(across);
        let (cw, ch) = (INNER.0 * across as f32 + 32.0, 58.0 + INNER.1 * rows.clamp(1, INNER_ROWS) as f32 + 12.0);
        let last = rect(M + (w - cw) / 2.0, M + (h - ch) / 2.0, cw, ch);
        let between = |a: f32, b: f32| a + (b - a) * k;
        let card = D2D_RECT_F { left: between(self.born.left, last.left), top: between(self.born.top, last.top), right: between(self.born.right, last.right), bottom: between(self.born.bottom, last.bottom) };
        c.fill(rect(M, M, w, h), 24.0, Color(0.0, 0.0, 0.0, if look.dark { 0.42 } else { 0.2 } * k.min(1.0)));
        c.fill(card, 26.0, mix(look.solid, Color(1.0, 1.0, 1.0, 0.97), if look.dark { 0.06 } else { 0.3 }));
        c.outline(grow(card, -0.5), 25.5, 1.0, look.edge);
        if k < 0.6 {
            self.items = Some(items);
            return;
        }
        let title = rect(last.left + 20.0, last.top + 12.0, cw - 40.0, 36.0);
        if self.naming {
            c.fill(title, 10.0, look.pill);
        } else if self.edit && ui.over(title) {
            c.fill(title, 10.0, look.pill);
        }
        c.text(folder, Font::Title, Align::Center, title, look.text);
        let half = c.text_width(folder, Font::Title) / 2.0;
        let middle = (title.left + title.right) / 2.0;
        if self.naming {
            c.fill(rect(middle + half + 2.0, title.top + 8.0, 1.5, 20.0), 0.7, look.text);
        } else if self.edit {
            draw_icon(c, Icon::Pencil, middle + half + 18.0, title.top + 18.0, 13.0, look.soft);
        }
        if ui.input.pressed {
            self.naming = self.edit && inside(title, ui.input.at);
        }
        let view = rect(last.left + 8.0, last.top + 56.0, cw - 16.0, ch - 62.0);
        wheel(ui, &mut self.inner_scroll, view, rows as f32 * INNER.1, INNER.1);
        self.pull(ui, true);
        let scroll = self.inner_scroll.value;
        let moving = self.drag.as_ref().filter(|d| d.inner && d.moving).map(|d| d.index);
        let outside = ui.input.at.is_none() || !inside(last, ui.input.at);
        let to = moving.zip(ui.input.at).filter(|_| !outside).map(|(_, (x, y))| {
            let gx = (x - last.left - 16.0) / INNER.0;
            let col = gx.floor().clamp(0.0, across as f32 - 1.0);
            let k = ((y - view.top + scroll) / INNER.1).floor().max(0.0) as usize * across + col as usize;
            (k + usize::from(gx - col > 0.5)).min(apps.len())
        });
        let mut take = None;
        if self.drag.as_ref().is_some_and(|d| d.inner) && ui.held.get() == 0 {
            self.drag = None;
            if let Some(from) = moving {
                match to {
                    Some(to) => start::shift(apps, from, if from < to { to - 1 } else { to }),
                    // Soltada fuera: sale de la carpeta.
                    None => take = Some(from),
                }
                *changed = true;
            }
        }
        c.clip(view, || {
            for (i, p) in apps.iter().enumerate() {
                let r = rect(last.left + 16.0 + INNER.0 * (i % across) as f32, view.top + (i / across) as f32 * INNER.1 - scroll, INNER.0, INNER.1);
                if r.bottom < view.top || r.top > view.bottom || moving == Some(i) {
                    continue;
                }
                let over = ui.over(r) && inside(view, ui.input.at);
                if over || (self.keys && self.picked == i) {
                    c.fill(grow(r, -4.0), 18.0, look.hover);
                }
                let x = r.left + (INNER.0 - 48.0) / 2.0;
                picture(c, &look, &p.key, &p.name, rect(x, r.top + 14.0, 48.0, 48.0), 1.0);
                c.text(&p.name, Font::Date, Align::Center, rect(r.left + 8.0, r.top + 70.0, INNER.0 - 16.0, 18.0), look.text);
                let badge = self.edit && badge(ui, x - 4.0, r.top + 14.0);
                if over && ui.input.pressed && self.unfold.target > 0.0 {
                    if badge {
                        take = Some(i);
                        *changed = true;
                    } else if self.edit {
                        ui.held.set(DRAGGING);
                        self.drag = ui.input.at.map(|from| Drag { index: i, inner: true, from, moving: false });
                    } else {
                        actions.push(Action::Launch(p.key.clone()));
                    }
                }
            }
            if let Some(to) = to {
                let (col, row) = if to > 0 && to.is_multiple_of(across) { (across, to / across - 1) } else { (to % across, to / across) };
                c.fill(rect(last.left + 14.5 + INNER.0 * col as f32, view.top + row as f32 * INNER.1 - scroll + 16.0, 3.0, 56.0), 1.5, look.text);
            }
        });
        if let (Some(p), Some((x, y))) = (moving.and_then(|i| apps.get(i)), ui.input.at)
            && self.drag.is_some()
        {
            picture(c, &look, &p.key, &p.name, rect(x - 28.0, y - 28.0, 56.0, 56.0), 0.92);
        }
        thumb(ui, view, scroll, rows as f32 * INNER.1);
        if let Some(i) = take {
            start::take_out(&mut items, f, i);
        }
        let gone = !items.get(f).is_some_and(Item::is_folder);
        self.items = Some(items);
        if gone || (ui.input.pressed && outside && self.drag.is_none()) {
            self.unfold.target = 0.0;
            if gone {
                self.unfold.snap();
                self.folder = None;
            } else if !shared.animate {
                self.unfold.snap();
            }
        }
    }
}

fn drop_at(items: &mut Vec<Item>, i: usize) {
    items.remove(i);
}

fn drop_join(items: &mut Vec<Item>, from: usize, onto: usize) {
    start::join(items, from, onto);
}

/// Qué hay bajo el ratón en un elemento.
enum Hit {
    App(String),
    Folder,
    /// La cruz de quitar.
    Badge,
}

fn tile_of(ui: &Ui, item: &Item, r: D2D_RECT_F, over: bool, target: bool, edit: bool, names: bool) -> Hit {
    let (c, look) = (ui.c, ui.look);
    let mut hit = Hit::Folder;
    match item {
        Item::App(p) => {
            if over || target {
                c.fill(r, 26.0, if target { look.hover.alpha(1.8) } else { look.pill });
            }
            let size = 56.0;
            picture(c, &look, &p.key, &p.name, rect(r.left + (TILE - size) / 2.0, r.top + (TILE - size) / 2.0, size, size), 1.0);
            hit = Hit::App(p.key.clone());
        }
        Item::Folder { apps, .. } => {
            c.fill(r, 26.0, if target { look.hover.alpha(1.8) } else if over { look.hover } else { look.pill });
            c.outline(grow(r, -0.5), 25.5, 1.0, look.edge);
            let step = (TILE - 16.0) / 2.0;
            let corner = |i: usize, x: f32, y: f32, step: f32| (x + step * (i % 2) as f32, y + step * (i / 2) as f32);
            // Tres grandes y, en la última esquina, las siguientes en pequeño.
            let big = if apps.len() > 4 { 3 } else { apps.len() };
            for (i, p) in apps.iter().take(big).enumerate() {
                let (x, y) = corner(i, r.left + 8.0, r.top + 8.0, step);
                let cell = rect(x, y, step, step);
                let on = over && !edit && inside(cell, ui.input.at);
                let size = if on { 36.0 } else { 32.0 };
                picture(c, &look, &p.key, &p.name, rect(x + (step - size) / 2.0, y + (step - size) / 2.0, size, size), 1.0);
                if on {
                    hit = Hit::App(p.key.clone());
                }
            }
            let (x, y) = corner(3, r.left + 8.0, r.top + 8.0, step);
            for (i, p) in apps.iter().skip(big).take(4).enumerate() {
                let (x, y) = corner(i, x + 4.0, y + 4.0, (step - 8.0) / 2.0);
                picture(c, &look, &p.key, &p.name, rect(x + 1.0, y + 1.0, 14.5, 14.5), 1.0);
            }
        }
    }
    if names {
        let name = match &hit {
            Hit::App(key) if item.is_folder() => item.apps().iter().find(|p| p.key == *key).map_or("", |p| &p.name),
            _ => item.name(),
        };
        c.text(name, Font::Date, Align::Center, rect(r.left - 14.0, r.bottom + 5.0, TILE + 28.0, 18.0), look.text);
    }
    if edit && badge(ui, r.left + 6.0, r.top + 6.0) { Hit::Badge } else { hit }
}

fn badge(ui: &Ui, x: f32, y: f32) -> bool {
    let over = ui.over(rect(x - 13.0, y - 13.0, 26.0, 26.0));
    ui.c.disc(x, y, 10.0, if over { Color(1.0, 0.36, 0.34, 1.0) } else { Color(0.45, 0.46, 0.5, 1.0) });
    draw_icon(ui.c, Icon::Close, x, y, 9.0, Color(1.0, 1.0, 1.0, 1.0));
    over
}

/// El icono de una app. Los de la lista se leen aparte: mientras llega uno, su inicial.
fn picture(c: &Canvas, look: &Look, key: &str, name: &str, r: D2D_RECT_F, alpha: f32) {
    let load = || match apps::ready_icon(key) {
        Some(p) => Some((*p).clone()),
        None if !key.starts_with(apps::APPS_FOLDER) => apps::icon(key, 64),
        None => None,
    };
    let ready = key.starts_with(apps::APPS_FOLDER) && apps::ready_icon(key).is_none();
    match if ready { None } else { c.cached(key, load) } {
        Some(b) => c.image(&b, r, alpha),
        None => {
            let size = r.right - r.left;
            c.fill(r, size * 0.27, look.hover);
            let font = if size > 40.0 { Font::Title } else if size > 20.0 { Font::Label } else { return };
            c.text(&name.chars().take(1).flat_map(char::to_uppercase).collect::<String>(), font, Align::Center, r, look.text);
        }
    }
}

/// La rueda, en píxeles, sin salirse de lo que hay.
fn wheel(ui: &Ui, scroll: &mut Spring, view: D2D_RECT_F, whole: f32, by: f32) {
    if ui.input.wheel != 0.0 {
        scroll.target -= ui.input.wheel.signum() * by;
    }
    scroll.target = scroll.target.clamp(0.0, (whole - (view.bottom - view.top)).max(0.0));
}

fn thumb(ui: &Ui, view: D2D_RECT_F, scroll: f32, whole: f32) {
    let tall = view.bottom - view.top;
    if whole <= tall + 1.0 {
        return;
    }
    let rail = tall - 12.0;
    let bar = (rail * tall / whole).max(28.0);
    let y = view.top + 6.0 + (rail - bar) * (scroll / (whole - tall)).clamp(0.0, 1.0);
    ui.c.fill(rect(view.right - 5.0, y, 3.5, bar), 1.75, ui.look.hover);
}
