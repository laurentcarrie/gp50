//! Écran d'édition d'un patch. Les modifications restent en mémoire jusqu'à
//! l'enregistrement dans le fichier YAML.

use std::path::{Path, PathBuf};

use gp50::catalog;
use gp50::git;
use gp50::library;
use gp50::ops;
use gp50::patch::{MODULES, Module, Patch};
use gp50::protocol::NAME_MAX_CHARS;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Cell, Row, Table, TableState};
use serde_yaml_ng::Value;

/// Lignes au-dessus des modules : nom, volume, BPM.
const HEADER_ROWS: usize = 4;
/// Ligne des boutons A et B.
const BUTTON_ROW: usize = 3;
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

/// Étiquette du module : en couleur s'il est allumé ou affecté à un bouton,
/// grisée sinon.
fn badge(module: &Module, starred: bool) -> Cell<'static> {
    let label = if module.module == "NS" {
        "N→S"
    } else {
        &module.module
    };
    let style = if module.etat == "on" || module.fs.as_u64().is_some() {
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

/// Les deux positions d'un bouton, désignées par la couleur de son voyant.
const POSITIONS: [(&str, Color); 2] = [("vert", Color::Green), ("rouge", Color::Red)];

/// État du module quand le bouton `n` (1 : A, 2 : B), enregistré de la couleur
/// `saved`, montre `color`. Chaque appui inverse ses modules. Un module sans
/// bouton garde son état ; celui de l'autre bouton n'est pas concerné.
fn state_at(module: &Module, n: u64, saved: &str, color: &str) -> Option<bool> {
    let on = module.etat == "on";
    match module.fs.as_u64() {
        Some(fs) if fs == n => Some(on == (saved == color)),
        Some(_) => None,
        None => Some(on),
    }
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
    /// Copier le patch de la pédale dans le fichier.
    Export,
    /// Ouvrir ou fermer l'accordeur de la pédale.
    Tuner,
    /// Lancer ou arrêter la boîte à rythmes.
    Drum,
    /// Motif suivant (1) ou précédent (-1) de la boîte à rythmes.
    DrumPattern(i8),
    /// Monter (1) ou baisser (-1) son volume.
    DrumVolume(i8),
    /// Appuyer sur le bouton A (0) ou B (1) de la pédale.
    Press(u8),
    Reload,
    Save {
        import: bool,
    },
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
    /// Le même patch dans le fichier et dans le dernier commit.
    file: Option<Patch>,
    committed: Option<Patch>,
    pedal: Option<Box<Patch>>,
    pedal_asked: bool,
    /// Bouton choisi sur la ligne des boutons : 0 pour A, 1 pour B.
    button: usize,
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

/// Le patch tel qu'enregistré : dans le fichier et dans le dernier commit.
fn stored(dir: &Path, slot: u8) -> (Option<Patch>, Option<Patch>) {
    let committed = git::committed(dir, &format!("{slot:02}.yml"))
        .and_then(|text| serde_yaml_ng::from_str(&text).ok());
    (ops::load(dir, slot).ok(), committed)
}

impl Editor {
    pub fn new(patch: Box<Patch>, source: String, dir: &Path) -> Self {
        let (file, committed) = stored(dir, patch.numero);
        Self {
            file,
            committed,
            pedal: None,
            pedal_asked: false,
            button: 0,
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
        (self.file, self.committed) = stored(&self.dir, self.patch.numero);
    }

    /// Vrai une seule fois tant que la valeur de la pédale reste à lire.
    pub fn ask_pedal(&mut self) -> bool {
        !std::mem::replace(&mut self.pedal_asked, true)
    }

    pub fn set_pedal(&mut self, patch: Box<Patch>) {
        self.pedal = Some(patch);
    }

    /// La pédale a changé : sa valeur est à relire.
    pub fn forget_pedal(&mut self) {
        self.pedal = None;
        self.pedal_asked = false;
    }

    /// Titres des colonnes de réglages, avec l'effet du module dans chaque source.
    fn params_header(&self, module: &Module) -> Row<'static> {
        let mine = effect_name(module);
        let mut cells = vec![
            Cell::from(format!("Module {}\nEffet", module.module)),
            Cell::from(format!("Mémoire\n{mine}")),
        ];
        for (label, source) in self.sources() {
            let other = source.and_then(|s| s.modules.iter().find(|n| n.module == module.module));
            let (name, differs) = other.map_or(("—".to_string(), false), |o| {
                (effect_name(o), effect_id(o) != effect_id(module))
            });
            let style = if differs {
                Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD)
            } else {
                Style::new()
            };
            cells.push(Cell::from(Text::from(vec![
                Line::from(label),
                Line::styled(name, style),
            ])));
        }
        cells.push(Cell::from("Bornes"));
        Row::new(cells).height(2)
    }

    fn sources(&self) -> [(&'static str, Option<&Patch>); 4] {
        [
            ("Fichier", self.file.as_ref()),
            ("Pédale", self.pedal.as_deref()),
            ("Git", self.committed.as_ref()),
            ("Named", self.named.as_ref()),
        ]
    }

    /// Colonnes Fichier, Pédale, Git et Named d'un réglage, en jaune quand elles
    /// diffèrent de la valeur en mémoire.
    fn other_values(&self, module: &Module, p: &catalog::Param) -> [Cell<'static>; 4] {
        self.sources().map(|(_, source)| {
            let other = source.and_then(|s| s.modules.iter().find(|n| n.module == module.module));
            let Some(other) = other else {
                return Cell::from("—").style(Style::new().add_modifier(Modifier::DIM));
            };
            // Un autre effet peut avoir un réglage de même nom.
            let Some(same) = params(other).iter().find(|o| o.name == p.name) else {
                return Cell::from("—").style(Style::new().fg(Color::Yellow));
            };
            let value = value_of(other, same);
            let differs = effect_id(other) != effect_id(module) || value != value_of(module, p);
            let text = value.to_string();
            let style = if differs {
                Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD)
            } else {
                Style::new()
            };
            Cell::from(text).style(style)
        })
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
            KeyCode::Char('e') => Outcome::Export,
            KeyCode::Char('t') => Outcome::Tuner,
            KeyCode::Char('d') => Outcome::Drum,
            KeyCode::Char('m') => Outcome::DrumPattern(1),
            KeyCode::Char('M') => Outcome::DrumPattern(-1),
            KeyCode::Char('+' | '=') => Outcome::DrumVolume(1),
            KeyCode::Char('-') => Outcome::DrumVolume(-1),
            KeyCode::Char('r') => {
                self.forget_pedal();
                Outcome::Stay
            }
            KeyCode::Char('1') => Outcome::Press(0),
            KeyCode::Char('2') => Outcome::Press(1),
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
            BUTTON_ROW => self.button = usize::from(delta > 0),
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

    /// Couleur du bouton (0 : A, 1 : B), prise dans `brut` si le champ est absent.
    fn button(patch: &Patch, i: usize) -> Option<String> {
        let field = [&patch.bouton_a, &patch.bouton_b][i];
        field.clone().or_else(|| {
            let (name, body) = patch.encode().ok()?;
            let decoded = Patch::decode(patch.numero, &name, &body).ok()?;
            [decoded.bouton_a, decoded.bouton_b][i].clone()
        })
    }

    /// Colonnes A et B d'un module : la lettre signifie « allumé », sa couleur
    /// dit dans quelle position du bouton. Un module sans bouton et toujours
    /// allumé a « ON » sur bleu dans les deux.
    fn position_cells(&self, module: &Module) -> Vec<Cell<'static>> {
        let style = Style::new().fg(Color::White).add_modifier(Modifier::BOLD);
        ["A", "B"]
            .into_iter()
            .enumerate()
            .map(|(i, label)| {
                let n = i as u64 + 1;
                let saved = Self::button(&self.patch, i).unwrap_or_else(|| "vert".into());
                let shade = POSITIONS
                    .into_iter()
                    .find(|(color, _)| state_at(module, n, &saved, color) == Some(true));
                let Some((_, shade)) = shade else {
                    return Cell::from("");
                };
                let (text, bg) = if module.fs.as_u64() == Some(n) {
                    (format!(" {label} "), shade)
                } else {
                    ("ON ".to_string(), Color::Blue)
                };
                Cell::from(Span::styled(text, style.bg(bg)))
            })
            .collect()
    }

    fn toggle_button(&mut self) {
        let next = match Self::button(&self.patch, self.button).as_deref() {
            Some("vert") => "rouge",
            _ => "vert",
        };
        let field = match self.button {
            0 => &mut self.patch.bouton_a,
            _ => &mut self.patch.bouton_b,
        };
        *field = Some(next.into());
        self.dirty = true;
    }

    /// Les boutons A et B, dessinés de la couleur de leur voyant : à gauche ceux
    /// du chargement du patch, à droite ceux de la pédale en ce moment. Celui que
    /// la barre d'espace change a un trait épais.
    fn buttons_row(&self) -> Row<'static> {
        let mut lines = [Vec::new(), Vec::new(), Vec::new()];
        let groups = [
            ("Défaut", Some(&*self.patch)),
            ("Pédale", self.pedal.as_deref()),
        ];
        for (group, (title, patch)) in groups.into_iter().enumerate() {
            for (at, line) in lines.iter_mut().enumerate() {
                let title = if at == 1 { title } else { "" };
                line.push(Span::raw(format!("{title:<7}")));
            }
            for (i, label) in ["A", "B"].into_iter().enumerate() {
                let color = patch.and_then(|p| Self::button(p, i));
                let style = match color.as_deref() {
                    Some("vert") => Style::new().fg(Color::Green),
                    Some("rouge") => Style::new().fg(Color::Red),
                    _ => Style::new().add_modifier(Modifier::DIM),
                }
                .add_modifier(Modifier::BOLD);
                let chosen = group == 0 && self.row == BUTTON_ROW && self.button == i;
                let art = if chosen {
                    ["┏━━━┓", "┃", "┗━━━┛"]
                } else {
                    ["╭───╮", "│", "╰───╯"]
                };
                lines[0].push(Span::styled(art[0], style));
                lines[1].push(Span::styled(
                    format!("{} {label} {}", art[1], art[1]),
                    style,
                ));
                lines[2].push(Span::styled(art[2], style));
                for line in &mut lines {
                    line.push(Span::raw(" "));
                }
            }
            if group == 0 {
                for line in &mut lines {
                    line.push(Span::raw("  "));
                }
            }
        }
        // Sous les boutons, les couleurs qui diffèrent dans le patch nommé.
        let named: Vec<String> = ["A", "B"]
            .into_iter()
            .enumerate()
            .filter_map(|(i, label)| {
                let other = Self::button(self.named.as_ref()?, i)?;
                (Some(&other) != Self::button(&self.patch, i).as_ref())
                    .then(|| format!("{label} {other}"))
            })
            .collect();
        let mut lines = lines.map(Line::from).to_vec();
        if !named.is_empty() {
            lines.push(Line::from(format!("       nommé : {}", named.join(", "))));
        }
        let height = lines.len() as u16;
        Row::new([Cell::from("\nBout."), Cell::from(Text::from(lines))]).height(height)
    }

    fn toggle(&mut self) {
        if self.row == BUTTON_ROW {
            self.toggle_button();
        }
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
            "←→ : valeur (PgUp/Dn : x10)  s : enreg.  e : 🎸→💻  i : 💻→🎸  1/2 : A/B  r : relire  d:batterie m/M:motif +/-:volume  Échap"
        } else {
            "←→/l:effet Espace:on/off f:FS Entrée:réglages s:enreg. e:🎸→💻 i:💻→🎸 1/2:A/B r:relire d:batterie m/M:motif +/-:volume"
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

    /// État des boutons A et B au chargement du patch, d'après les modules affectés.
    fn buttons(&self) -> String {
        let [a, b] = [1, 2].map(|n| {
            let modules: Vec<String> = self
                .patch
                .modules
                .iter()
                .filter(|m| m.fs.as_u64() == Some(n))
                .map(|m| format!("{} {}", m.module, m.etat))
                .collect();
            if modules.is_empty() {
                "—".to_string()
            } else {
                modules.join(", ")
            }
        });
        format!(" A : {a}   B : {b} ")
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
        let (rows, widths, header, selected): (Vec<Row>, Vec<Constraint>, Row, usize) = match self
            .param
        {
            Some(selected) => {
                let module = &self.patch.modules[self.row - HEADER_ROWS];
                let rows = params(module)
                    .iter()
                    .map(|p| {
                        let value = value_of(module, p);
                        let [file, pedal, committed, named] = self.other_values(module, p);
                        Row::new([
                            Cell::from(p.name.clone()),
                            Cell::from(format!("{value} {}", p.unit)),
                            file,
                            pedal,
                            committed,
                            named,
                            Cell::from(format!("{} à {}", p.min, p.max)),
                        ])
                    })
                    .collect();
                let mut widths = vec![Constraint::Min(14)];
                widths.extend([Constraint::Length(11); 5]);
                widths.push(Constraint::Length(9));
                (rows, widths, self.params_header(module), selected)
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
                    self.buttons_row(),
                ];
                rows.extend(self.patch.modules.iter().map(|m| {
                    let modifier = if m.etat == "on" {
                        Modifier::BOLD
                    } else {
                        Modifier::DIM
                    };
                    let text = Style::new().add_modifier(modifier);
                    let named = self.named_module(m);
                    let mut cells = vec![
                        badge(m, named.is_some_and(|n| settings_differ(m, n))),
                        Cell::from(with_named(effect_name(m), named.map(effect_name))).style(text),
                        Cell::from(with_named(m.etat.clone(), named.map(|n| n.etat.clone())))
                            .style(text),
                        Cell::from(with_named(fs_text(m), named.map(fs_text))).style(text),
                    ];
                    cells.extend(self.position_cells(m));
                    Row::new(cells)
                }));
                (
                    rows,
                    vec![
                        Constraint::Length(6),
                        Constraint::Min(16),
                        Constraint::Length(9),
                        Constraint::Length(9),
                        Constraint::Length(3),
                        Constraint::Length(3),
                    ],
                    Row::new(["Module", "Effet", "État", "FS", " A", " B"]),
                    self.row,
                )
            }
        };
        let mut block = Block::bordered().title(title);
        if self.param.is_none() {
            block = block.title_bottom(self.buttons());
        }
        let table = Table::new(rows, widths)
            .header(header.style(Style::new().add_modifier(Modifier::UNDERLINED)))
            // Pas d'inversion vidéo : elle masquerait la couleur des modules.
            .highlight_symbol("▶ ")
            // Le soulignement abîmerait le dessin des boutons.
            .row_highlight_style(if self.param.is_none() && self.row == BUTTON_ROW {
                Style::new()
            } else {
                Style::new().add_modifier(Modifier::UNDERLINED)
            })
            .block(block);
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
    fn each_button_changes_color_on_its_own() {
        let mut e = editor();
        e.row = BUTTON_ROW;
        let before = [0, 1].map(|i| Editor::button(&e.patch, i));
        press(&mut e, &[KeyCode::Right, KeyCode::Char(' ')]);
        assert_eq!(Editor::button(&e.patch, 0), before[0]);
        assert_ne!(Editor::button(&e.patch, 1), before[1]);
        assert!(e.patch.encode().is_ok());
    }

    #[test]
    fn each_button_position_has_its_module_state() {
        let mut module = editor().patch.modules.remove(0);
        module.fs = 1.into();
        module.etat = "off".into();
        assert_eq!(state_at(&module, 1, "vert", "vert"), Some(false));
        assert_eq!(state_at(&module, 1, "vert", "rouge"), Some(true));
        assert_eq!(state_at(&module, 1, "rouge", "vert"), Some(true));
        assert_eq!(state_at(&module, 2, "vert", "rouge"), None);
        module.fs = "off".into();
        assert_eq!(state_at(&module, 1, "vert", "rouge"), Some(false));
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
