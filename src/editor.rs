//! Écran d'édition d'un patch. Les modifications restent en mémoire jusqu'à
//! l'enregistrement dans le fichier YAML.

use std::path::{Path, PathBuf};

use gp50::catalog;
use gp50::library;
use gp50::patch::{MODULES, Module, Patch};
use gp50::protocol::NAME_MAX_CHARS;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, Cell, Row, Table, TableState};
use serde_yaml_ng::Value;

/// Lignes au-dessus des modules : nom, volume, BPM.
const HEADER_ROWS: usize = 3;
/// Limites de la pédale : 3 modules par footswitch.
const PER_FOOTSWITCH: usize = 3;

/// Couleur de chaque module à l'écran de la pédale, comme dans Valeton Suite
/// (palette relevée par le projet drewmerc302/valeton-gp50).
fn module_color(module: &str) -> Color {
    let (r, g, b) = match module {
        "NR" => (0xd8, 0xd8, 0xd8),
        "PRE" => (0x93, 0x33, 0xea),
        "DST" => (0xe0, 0x40, 0x4d),
        "NS" => (0x7c, 0x3a, 0xed),
        "AMP" => (0xe0, 0x8a, 0x1e),
        "CAB" => (0xb0, 0x6a, 0x30),
        "EQ" => (0xbd, 0x94, 0x55),
        "MOD" => (0x2f, 0xb3, 0xcc),
        "DLY" => (0xe0, 0x55, 0x9a),
        "RVB" => (0x3f, 0x7d, 0xe0),
        _ => (0x8d, 0x93, 0x9c),
    };
    Color::Rgb(r, g, b)
}

/// Étiquette du module : en couleur s'il est allumé, grisée sinon.
fn badge(module: &Module, starred: bool) -> Cell<'static> {
    let label = if module.module == "NS" {
        "N→S"
    } else {
        &module.module
    };
    let style = if module.etat == "on" {
        let text = if module.module == "NR" {
            Color::Black
        } else {
            Color::White
        };
        Style::new().fg(text).bg(module_color(&module.module))
    } else {
        Style::new()
            .fg(Color::Rgb(0x9a, 0x9a, 0x9a))
            .bg(Color::Rgb(0x4a, 0x4a, 0x4a))
    };
    let star = if starred { "*" } else { "" };
    Cell::from(format!(" {:<4} ", format!("{label}{star}")))
        .style(style.add_modifier(Modifier::BOLD))
}

/// `value`, suivie de celle du patch nommé entre parenthèses si elle diffère.
fn with_named(value: String, named: Option<String>) -> String {
    match named {
        Some(other) if other != value => format!("{value} ({other})"),
        _ => value,
    }
}

/// Valeur d'un réglage, ou celle par défaut de l'effet s'il est absent.
fn value_of(module: &Module, p: &catalog::Param) -> f64 {
    let value = module
        .reglages
        .get(p.name.as_str())
        .and_then(Value::as_f64)
        .unwrap_or_else(|| f64::from(p.default));
    (value * 1000.0).round() / 1000.0
}

/// L'effet ou l'un de ses réglages diffère du patch nommé.
fn settings_differ(module: &Module, named: &Module) -> bool {
    effect_id(module) != effect_id(named)
        || params(module)
            .iter()
            .any(|p| value_of(module, p) != value_of(named, p))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome {
    Stay,
    Close,
    Quit,
    Reload,
    Save { import: bool },
}

pub struct Editor {
    pub patch: Box<Patch>,
    /// `named/<nom>.yml`, pour signaler les écarts.
    named: Option<Patch>,
    dir: PathBuf,
    pub source: String,
    pub dirty: bool,
    row: usize,
    /// Ligne choisie dans l'écran des réglages du module courant.
    param: Option<usize>,
    /// Ligne choisie dans la liste des effets du module courant.
    choice: Option<usize>,
    /// Nom en cours de saisie.
    input: Option<String>,
    /// Action en attente de l'abandon des modifications.
    discard: Option<Outcome>,
    message: Option<String>,
}

fn module_index(module: &Module) -> Option<usize> {
    MODULES.iter().position(|&m| m == module.module)
}

fn effect_id(module: &Module) -> Option<(usize, u32)> {
    let m = module_index(module)?;
    Some((m, catalog::find(m, &module.effet)?))
}

fn params(module: &Module) -> &'static [catalog::Param] {
    effect_id(module)
        .and_then(|(m, id)| catalog::get(m, id))
        .map_or(&[], |e| &e.params)
}

/// Les captures N→S n'ont pas de nom, seulement un emplacement.
fn effect_name(module: &Module) -> String {
    match effect_id(module) {
        Some((m, id)) if MODULES[m] == "NS" => format!("SnapTone, emplacement {}", id & 0xFF),
        Some((m, id)) if module.effet.starts_with("0x") => catalog::get(m, id).map_or_else(
            || module.effet.clone(),
            |e| format!("{} ({})", e.name, module.effet),
        ),
        _ => module.effet.clone(),
    }
}

fn number(v: f64) -> Value {
    let v = (v * 1000.0).round() / 1000.0;
    if v.fract() == 0.0 {
        Value::from(v as i64)
    } else {
        Value::from(v)
    }
}

fn fs_text(module: &Module) -> String {
    match module.fs.as_u64() {
        Some(n) => n.to_string(),
        None => "off".into(),
    }
}

impl Editor {
    pub fn new(patch: Box<Patch>, source: String, dir: &Path) -> Self {
        Self {
            named: library::load_named(dir, &patch.nom),
            dir: dir.to_path_buf(),
            patch,
            source,
            dirty: false,
            row: HEADER_ROWS,
            param: None,
            choice: None,
            input: None,
            discard: None,
            message: None,
        }
    }

    pub fn saved(&mut self, source: String) {
        self.dirty = false;
        self.source = source;
        self.named = library::load_named(&self.dir, &self.patch.nom);
    }

    pub fn key(&mut self, code: KeyCode) -> Outcome {
        self.message = None;
        if let Some(action) = self.discard.take() {
            return if matches!(code, KeyCode::Char('o' | 'y')) {
                action
            } else {
                Outcome::Stay
            };
        }
        if self.input.is_some() {
            self.type_name(code);
            return Outcome::Stay;
        }
        match code {
            _ if self.choice.is_some() => {
                self.choice_key(code);
                Outcome::Stay
            }
            KeyCode::Char('s') => Outcome::Save { import: false },
            KeyCode::Char('i') => Outcome::Save { import: true },
            KeyCode::Char('p') => self.leave(Outcome::Reload),
            KeyCode::Char('q') => self.leave(Outcome::Quit),
            _ => match self.param {
                Some(param) => self.params_key(code, param),
                None => self.modules_key(code),
            },
        }
    }

    fn leave(&mut self, action: Outcome) -> Outcome {
        if self.dirty {
            self.discard = Some(action);
            Outcome::Stay
        } else {
            action
        }
    }

    fn type_name(&mut self, code: KeyCode) {
        let Some(input) = &mut self.input else { return };
        match code {
            KeyCode::Char(c)
                if input.chars().count() < NAME_MAX_CHARS && u8::try_from(c).is_ok() =>
            {
                input.push(c)
            }
            KeyCode::Backspace => {
                input.pop();
            }
            KeyCode::Enter => {
                let name = self.input.take().unwrap_or_default();
                self.dirty |= name != self.patch.nom;
                self.patch.nom = name;
                self.named = library::load_named(&self.dir, &self.patch.nom);
            }
            KeyCode::Esc => self.input = None,
            _ => {}
        }
    }

    fn modules_key(&mut self, code: KeyCode) -> Outcome {
        let last = HEADER_ROWS + self.patch.modules.len() - 1;
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.row = self.row.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => self.row = (self.row + 1).min(last),
            KeyCode::Left => self.change(-1),
            KeyCode::Right => self.change(1),
            KeyCode::PageDown => self.change(-10),
            KeyCode::PageUp => self.change(10),
            KeyCode::Char(' ') => self.toggle(),
            KeyCode::Char('f') => self.cycle_footswitch(),
            KeyCode::Char('l') => self.open_choices(),
            KeyCode::Enter if self.row == 0 => self.input = Some(self.patch.nom.clone()),
            KeyCode::Enter if self.row >= HEADER_ROWS => {
                if params(&self.patch.modules[self.row - HEADER_ROWS]).is_empty() {
                    self.message = Some("Cet effet n'a pas de réglage".into());
                } else {
                    self.param = Some(0);
                }
            }
            KeyCode::Esc | KeyCode::Backspace => return self.leave(Outcome::Close),
            _ => {}
        }
        Outcome::Stay
    }

    fn params_key(&mut self, code: KeyCode, param: usize) -> Outcome {
        let last = params(&self.patch.modules[self.row - HEADER_ROWS]).len() - 1;
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.param = Some(param.saturating_sub(1)),
            KeyCode::Down | KeyCode::Char('j') => self.param = Some((param + 1).min(last)),
            KeyCode::Left => self.adjust(param, -1),
            KeyCode::Right => self.adjust(param, 1),
            KeyCode::PageDown => self.adjust(param, -10),
            KeyCode::PageUp => self.adjust(param, 10),
            KeyCode::Esc | KeyCode::Enter | KeyCode::Backspace => self.param = None,
            _ => {}
        }
        Outcome::Stay
    }

    fn open_choices(&mut self) {
        let Some(i) = self.row.checked_sub(HEADER_ROWS) else {
            self.message = Some("Placez-vous sur un module pour voir ses effets".into());
            return;
        };
        let module = &self.patch.modules[i];
        if let Some((m, id)) = effect_id(module) {
            let ids = catalog::ids(m);
            self.choice = Some(ids.iter().position(|&other| other == id).unwrap_or(0));
        }
    }

    fn choice_key(&mut self, code: KeyCode) {
        let Some(at) = self.choice else { return };
        let index = self.row - HEADER_ROWS;
        let Some(m) = module_index(&self.patch.modules[index]) else {
            return;
        };
        let ids = catalog::ids(m);
        let last = ids.len().saturating_sub(1);
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.choice = Some(at.saturating_sub(1)),
            KeyCode::Down | KeyCode::Char('j') => self.choice = Some((at + 1).min(last)),
            KeyCode::PageUp => self.choice = Some(at.saturating_sub(10)),
            KeyCode::PageDown => self.choice = Some((at + 10).min(last)),
            KeyCode::Home => self.choice = Some(0),
            KeyCode::End => self.choice = Some(last),
            KeyCode::Enter => {
                // Reprendre l'effet courant ne doit pas effacer ses réglages.
                if effect_id(&self.patch.modules[index]) != Some((m, ids[at])) {
                    self.set_effect(index, m, ids[at]);
                }
                self.choice = None;
            }
            KeyCode::Esc | KeyCode::Backspace | KeyCode::Char('q') => self.choice = None,
            _ => {}
        }
    }

    fn set_effect(&mut self, index: usize, m: usize, id: u32) {
        let module = &mut self.patch.modules[index];
        module.effet = catalog::label(m, id);
        // Un nouvel effet repart de ses valeurs par défaut.
        module.reglages = params(module)
            .iter()
            .map(|p| (p.name.as_str().into(), number(f64::from(p.default))))
            .collect();
        self.dirty = true;
    }

    /// Volume, BPM ou effet de la ligne choisie.
    fn change(&mut self, delta: i32) {
        match self.row {
            0 => {}
            1 => {
                let v = (i32::from(self.patch.volume) + delta).clamp(0, 100) as u8;
                self.dirty |= v != self.patch.volume;
                self.patch.volume = v;
            }
            2 => {
                let v = (self.patch.bpm as i32 + delta).clamp(40, 300) as u32;
                self.dirty |= v != self.patch.bpm;
                self.patch.bpm = v;
            }
            row => self.change_effect(row - HEADER_ROWS, delta.signum()),
        }
    }

    fn change_effect(&mut self, index: usize, delta: i32) {
        let module = &self.patch.modules[index];
        let Some(m) = module_index(module) else {
            return;
        };
        let ids = catalog::ids(m);
        if ids.is_empty() {
            return;
        }
        let current =
            catalog::find(m, &module.effet).and_then(|id| ids.iter().position(|&i| i == id));
        let next = match current {
            Some(at) => (at as i32 + delta).rem_euclid(ids.len() as i32) as usize,
            None => 0,
        };
        self.set_effect(index, m, ids[next]);
    }

    /// Liste des effets possibles pour le module courant.
    fn draw_choices(&self, frame: &mut Frame, area: Rect, selected: usize) {
        let module = &self.patch.modules[self.row - HEADER_ROWS];
        let Some(m) = module_index(module) else {
            return;
        };
        let current = effect_id(module).map(|(_, id)| id);
        let named = self
            .named_module(module)
            .and_then(effect_id)
            .map(|(_, id)| id);
        let rows = catalog::ids(m).into_iter().map(|id| {
            let effect = catalog::get(m, id);
            let name = if MODULES[m] == "NS" {
                format!("SnapTone, emplacement {}", id & 0xFF)
            } else {
                effect.map_or_else(|| catalog::label(m, id), |e| e.name.clone())
            };
            let origin = effect.map_or("", |e| e.origin.as_str());
            let mut note = Vec::new();
            if current == Some(id) {
                note.push("actuel");
            }
            if named == Some(id) {
                note.push("nommé");
            }
            Row::new([name, origin.to_string(), note.join(", ")])
        });
        let widths = [
            Constraint::Length(26),
            Constraint::Min(20),
            Constraint::Length(14),
        ];
        let table = Table::new(rows, widths)
            .highlight_symbol("▶ ")
            .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED))
            .block(Block::bordered().title(format!(" Effets du module {} ", module.module)));
        let mut state = TableState::new().with_selected(Some(selected));
        frame.render_stateful_widget(table, area, &mut state);
    }

    fn toggle(&mut self) {
        if let Some(i) = self.row.checked_sub(HEADER_ROWS) {
            let module = &mut self.patch.modules[i];
            module.etat = if module.etat == "on" { "off" } else { "on" }.into();
            self.dirty = true;
        }
    }

    /// off -> 1 -> 2 -> off, en sautant un footswitch déjà plein.
    fn cycle_footswitch(&mut self) {
        let Some(i) = self.row.checked_sub(HEADER_ROWS) else {
            return;
        };
        let current = self.patch.modules[i].fs.as_u64().unwrap_or(0);
        let free = |n: u64| {
            let used = self
                .patch
                .modules
                .iter()
                .filter(|m| m.fs.as_u64() == Some(n))
                .count();
            used < PER_FOOTSWITCH
        };
        let next = (current + 1..=2).find(|&n| free(n)).unwrap_or(0);
        if next == current {
            self.message = Some("Les deux footswitches ont déjà 3 modules".into());
            return;
        }
        self.patch.modules[i].fs = if next == 0 { "off".into() } else { next.into() };
        self.dirty = true;
    }

    fn adjust(&mut self, param: usize, steps: i32) {
        let module = &mut self.patch.modules[self.row - HEADER_ROWS];
        let p = &params(module)[param];
        let key = Value::from(p.name.as_str());
        let old = module
            .reglages
            .get(&key)
            .and_then(Value::as_f64)
            .unwrap_or_else(|| f64::from(p.default));
        // Les bornes du catalogue sont des f32 : arrondir avant de comparer.
        let round = |v: f32| (f64::from(v) * 1000.0).round() / 1000.0;
        let step = if p.step > 0.0 { round(p.step) } else { 1.0 };
        let new =
            (old + f64::from(steps) * step).clamp(round(p.min), round(p.max).max(round(p.min)));
        if new != old {
            module.reglages.insert(key, number(new));
            self.dirty = true;
        }
    }

    /// Question ou avertissement à afficher à la place de l'état.
    pub fn prompt(&self) -> Option<&str> {
        if self.discard.is_some() {
            Some("Abandonner les modifications non enregistrées ? (o/n)")
        } else {
            self.message.as_deref()
        }
    }

    pub fn help(&self) -> &'static str {
        if self.choice.is_some() {
            "↑↓ PgUp/Dn : choisir  Entrée : valider  Échap : annuler"
        } else if self.input.is_some() {
            "Entrée : valider  Échap : annuler"
        } else if self.param.is_some() {
            "←→ : valeur (PgUp/Dn : x10)  s : enregistrer  i : vers pédale  Échap : retour"
        } else {
            "←→/l : effet  Espace : on/off  f : FS  Entrée : réglages  s : enreg.  i : pédale"
        }
    }

    /// Le même module dans le patch nommé.
    fn named_module(&self, module: &Module) -> Option<&Module> {
        self.named
            .as_ref()?
            .modules
            .iter()
            .find(|n| n.module == module.module)
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect) {
        if let Some(selected) = self.choice {
            self.draw_choices(frame, area, selected);
            return;
        }
        let mark = if self.dirty { " (modifié)" } else { "" };
        let title = format!(
            " {:02}  {} — {}{mark} ",
            self.patch.numero, self.patch.nom, self.source
        );
        let (rows, widths, header, selected): (Vec<Row>, Vec<Constraint>, Vec<String>, usize) =
            match self.param {
                Some(selected) => {
                    let module = &self.patch.modules[self.row - HEADER_ROWS];
                    // Avec un autre effet, les réglages ne sont pas comparables.
                    let named = self.named_module(module);
                    let same_effect = named.filter(|n| effect_id(n) == effect_id(module));
                    let rows = params(module)
                        .iter()
                        .map(|p| {
                            let value = value_of(module, p);
                            let other = same_effect.map(|n| value_of(n, p).to_string());
                            let shown = with_named(value.to_string(), other);
                            Row::new([
                                p.name.clone(),
                                format!("{shown} {}", p.unit),
                                format!("{} à {}", p.min, p.max),
                            ])
                        })
                        .collect();
                    let mut title = format!("{} : {}", module.module, effect_name(module));
                    if let Some(other) = named.filter(|_| same_effect.is_none()) {
                        title += &format!(" (nommé : {})", effect_name(other));
                    }
                    (
                        rows,
                        vec![
                            Constraint::Length(48),
                            Constraint::Length(16),
                            Constraint::Min(10),
                        ],
                        vec![title, "Valeur".into(), "Bornes".into()],
                        selected,
                    )
                }
                None => {
                    let name = match &self.input {
                        Some(input) => format!("{input}_"),
                        None => self.patch.nom.clone(),
                    };
                    let mut rows = vec![
                        Row::new(["Nom".to_string(), name]),
                        Row::new(["Volume".to_string(), self.patch.volume.to_string()]),
                        Row::new(["BPM".to_string(), self.patch.bpm.to_string()]),
                    ];
                    rows.extend(self.patch.modules.iter().map(|m| {
                        let modifier = if m.etat == "on" {
                            Modifier::BOLD
                        } else {
                            Modifier::DIM
                        };
                        let text = Style::new().add_modifier(modifier);
                        let named = self.named_module(m);
                        Row::new([
                            badge(m, named.is_some_and(|n| settings_differ(m, n))),
                            Cell::from(with_named(effect_name(m), named.map(effect_name)))
                                .style(text),
                            Cell::from(with_named(m.etat.clone(), named.map(|n| n.etat.clone())))
                                .style(text),
                            Cell::from(with_named(fs_text(m), named.map(fs_text))).style(text),
                        ])
                    }));
                    (
                        rows,
                        vec![
                            Constraint::Length(6),
                            Constraint::Min(16),
                            Constraint::Length(9),
                            Constraint::Length(9),
                        ],
                        ["Module", "Effet", "État", "FS"].map(String::from).to_vec(),
                        self.row,
                    )
                }
            };
        let table = Table::new(rows, widths)
            .header(Row::new(header).style(Style::new().add_modifier(Modifier::UNDERLINED)))
            // Pas d'inversion vidéo : elle masquerait la couleur des modules.
            .highlight_symbol("▶ ")
            .row_highlight_style(Style::new().add_modifier(Modifier::UNDERLINED))
            .block(Block::bordered().title(title));
        let mut state = TableState::new().with_selected(Some(selected));
        frame.render_stateful_widget(table, area, &mut state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> Editor {
        let body: [u8; 511] = *include_bytes!("../tests/fixtures/01.bin");
        Editor::new(
            Box::new(Patch::decode(1, &[0; 16], &body).unwrap()),
            "test".into(),
            Path::new("/nonexistent/patches"),
        )
    }

    fn press(editor: &mut Editor, keys: &[KeyCode]) -> Outcome {
        keys.iter().map(|&k| editor.key(k)).last().unwrap()
    }

    fn select(editor: &mut Editor, label: &str) {
        editor.row = HEADER_ROWS
            + editor
                .patch
                .modules
                .iter()
                .position(|m| m.module == label)
                .unwrap();
    }

    #[test]
    fn edited_values_end_up_in_the_patch() {
        let mut e = editor();
        select(&mut e, "AMP");
        press(
            &mut e,
            &[
                KeyCode::Char(' '),
                KeyCode::Right,
                KeyCode::Enter,
                KeyCode::Right,
            ],
        );
        let (name, body) = e.patch.encode().unwrap();
        let again = Patch::decode(1, &name, &body).unwrap();
        let amp = |p: &Patch| {
            let m = p.modules.iter().find(|m| m.module == "AMP").unwrap();
            (m.etat.clone(), m.effet.clone(), m.reglages.clone())
        };
        assert_eq!(amp(&again), amp(&e.patch));
        assert_eq!(amp(&again).0, "off");
        assert!(e.dirty);
    }

    #[test]
    fn a_footswitch_takes_three_modules_at_most() {
        let mut e = editor();
        for label in ["NR", "PRE", "AMP", "CAB", "EQ", "MOD"] {
            select(&mut e, label);
            e.key(KeyCode::Char('f'));
        }
        for n in [1, 2] {
            let used = e
                .patch
                .modules
                .iter()
                .filter(|m| m.fs.as_u64() == Some(n))
                .count();
            assert_eq!(used, PER_FOOTSWITCH, "footswitch {n}");
        }
    }

    #[test]
    fn every_parameter_stays_within_bounds() {
        let mut e = editor();
        select(&mut e, "DLY");
        e.key(KeyCode::Enter);
        for _ in 0..200 {
            e.key(KeyCode::PageUp);
        }
        let module = &e.patch.modules[e.row - HEADER_ROWS];
        let first = &params(module)[0];
        let value = module
            .reglages
            .get(first.name.as_str())
            .unwrap()
            .as_f64()
            .unwrap();
        assert_eq!(value, f64::from(first.max));
    }

    #[test]
    fn the_name_input_stops_at_ten_characters() {
        let mut e = editor();
        e.row = 0;
        e.key(KeyCode::Enter);
        for _ in 0..20 {
            e.key(KeyCode::Char('a'));
        }
        e.key(KeyCode::Enter);
        assert_eq!(e.patch.nom, "a".repeat(NAME_MAX_CHARS));
    }

    #[test]
    fn differences_with_the_named_patch_are_shown() {
        let same = with_named("on".into(), Some("on".into()));
        assert_eq!(same, "on");
        assert_eq!(with_named("1".into(), Some("off".into())), "1 (off)");
        assert_eq!(with_named("on".into(), None), "on");
    }

    #[test]
    fn a_changed_parameter_is_detected() {
        let mut e = editor();
        select(&mut e, "AMP");
        let index = e.row - HEADER_ROWS;
        let named = editor().patch;
        assert!(!settings_differ(
            &e.patch.modules[index],
            &named.modules[index]
        ));
        press(&mut e, &[KeyCode::Enter, KeyCode::Right]);
        assert!(settings_differ(
            &e.patch.modules[index],
            &named.modules[index]
        ));
    }

    #[test]
    fn an_effect_is_picked_from_the_list() {
        let mut e = editor();
        select(&mut e, "AMP");
        let index = e.row - HEADER_ROWS;
        let before = e.patch.modules[index].effet.clone();
        press(&mut e, &[KeyCode::Char('l'), KeyCode::Enter]);
        assert!(!e.dirty, "l'effet courant est repris tel quel");
        press(&mut e, &[KeyCode::Char('l'), KeyCode::Down, KeyCode::Enter]);
        assert_ne!(e.patch.modules[index].effet, before);
        assert!(e.patch.encode().is_ok());
    }

    #[test]
    fn leaving_with_changes_asks_first() {
        let mut e = editor();
        assert_eq!(e.key(KeyCode::Esc), Outcome::Close);
        e.row = 0;
        press(
            &mut e,
            &[KeyCode::Enter, KeyCode::Char('A'), KeyCode::Enter],
        );
        assert_eq!(e.patch.nom, "A");
        assert_eq!(e.key(KeyCode::Esc), Outcome::Stay);
        assert_eq!(e.key(KeyCode::Char('n')), Outcome::Stay);
        assert_eq!(
            press(&mut e, &[KeyCode::Esc, KeyCode::Char('o')]),
            Outcome::Close
        );
    }
}
