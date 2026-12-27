//! Interface ratatui. Les échanges MIDI tournent dans un fil séparé.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;
use gp50::device::Device;
use gp50::git;
use gp50::library::{self, Named};
use gp50::ops;
use gp50::patch::{Patch, name_to_string};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::{DefaultTerminal, Frame};

use crate::editor::{Editor, Outcome};

enum Message {
    Names(Vec<String>, u8),
    Progress(String),
    Compared(u8, bool, Named),
    Git(Option<git::Marks>),
    Finished(String),
    Detail(Box<Patch>),
    /// Patch de la pédale, à comparer dans l'éditeur.
    Pedal(Box<Patch>),
}

#[derive(Clone, Copy)]
enum Action {
    Export,
    Import,
    /// Remplacer un fichier de `named/`.
    SaveNamed,
}

fn library_name(path: &Path) -> String {
    path.file_stem()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

fn modified(path: &Path) -> Option<SystemTime> {
    path.metadata().and_then(|m| m.modified()).ok()
}

fn forward(tx: &Sender<Message>) -> impl FnMut(ops::Event) {
    move |event| {
        let _ = tx.send(match event {
            ops::Event::Status(line) => Message::Progress(line),
            ops::Event::Compared { slot, same, named } => Message::Compared(slot, same, named),
            ops::Event::Git(marks) => Message::Git(marks),
        });
    }
}

/// Résultat de la dernière comparaison d'un patch de la pédale.
struct Comparison {
    same: bool,
    named: Named,
    /// Date du fichier comparé.
    date: Option<SystemTime>,
}

struct App {
    dir: PathBuf,
    names: Vec<String>,
    list: ListState,
    status: String,
    busy: bool,
    quitting: bool,
    /// Le patch actif reste à vérifier après la première connexion.
    verify_at_start: bool,
    /// Patch à rouvrir dans l'éditeur après sa copie depuis la pédale.
    reload: Option<u8>,
    /// Dernier ordre envoyé à l'accordeur : la pédale ne donne pas son état.
    tuner: bool,
    /// Dernier ordre envoyé à la boîte à rythmes.
    drum: bool,
    pattern: Option<u8>,
    volume: Option<u8>,
    confirm: Option<(Action, Vec<u8>)>,
    /// Résultat de la comparaison par patch, avec la date du fichier comparé.
    compared: HashMap<u8, Comparison>,
    /// Choix d'un patch nommé à affecter : fichiers, ligne, emplacement.
    picker: Option<(Vec<PathBuf>, ListState, u8)>,
    /// Patch en cours d'édition.
    editor: Option<Editor>,
    /// Patch actif sur la pédale, inconnu tant qu'elle n'a pas répondu.
    pedal: Option<u8>,
    /// État git des fichiers à la dernière vérification.
    marks: git::Marks,
    /// Dernier déplacement dans la liste.
    moved: Instant,
    cancel: Arc<AtomicBool>,
    tx: Sender<Message>,
    rx: Receiver<Message>,
}

impl App {
    fn spawn(
        &mut self,
        job: impl FnOnce(&Sender<Message>, &AtomicBool) -> Result<String> + Send + 'static,
    ) {
        self.busy = true;
        self.cancel.store(false, Ordering::Relaxed);
        let (tx, cancel) = (self.tx.clone(), self.cancel.clone());
        thread::spawn(move || {
            let text = job(&tx, &cancel).unwrap_or_else(|e| format!("Erreur : {e:#}"));
            let _ = tx.send(Message::Finished(text));
        });
    }

    fn refresh(&mut self) {
        self.status = "Lecture des noms…".into();
        self.spawn(|tx, _| {
            let mut dev = Device::open()?;
            let names = dev.names()?.iter().map(name_to_string).collect();
            let _ = tx.send(Message::Names(names, dev.current_patch()?));
            Ok("Pédale connectée".into())
        });
    }

    fn start(&mut self, action: Action, slots: Vec<u8>) {
        let dir = self.dir.clone();
        self.spawn(move |tx, cancel| {
            let mut progress = forward(tx);
            let done = match action {
                Action::Export => ops::export(&dir, &slots, cancel, &mut progress),
                Action::Import => ops::import(&dir, &slots, cancel, &mut progress),
                Action::SaveNamed => unreachable!("traité sans la pédale"),
            }?;
            // Les noms ont pu changer sur la pédale.
            if matches!(action, Action::Import) {
                let mut dev = Device::open()?;
                let names = dev.names()?.iter().map(name_to_string).collect();
                let _ = tx.send(Message::Names(names, dev.current_patch()?));
            }
            Ok(done)
        });
    }

    /// Lit le patch de la pédale pour le comparer dans l'éditeur, sans changer
    /// le message affiché.
    fn compare_with_pedal(&mut self) {
        if self.busy {
            return;
        }
        let Some(editor) = &mut self.editor else {
            return;
        };
        let slot = editor.patch.numero;
        if !editor.ask_pedal() {
            return;
        }
        let status = self.status.clone();
        self.spawn(move |tx, _| {
            let _ = tx.send(Message::Pedal(Box::new(ops::read(slot)?)));
            Ok(status)
        });
    }

    /// Actionne un bouton au pied sur le patch actif, sans rien enregistrer.
    fn press(&mut self, button: u8) {
        match Device::open().and_then(|mut dev| dev.press(button)) {
            Ok(()) => {
                let label = ["A", "B"][usize::from(button.min(1))];
                self.status = format!("Bouton {label} actionné sur la pédale");
                // La comparaison ne vaut plus, la pédale a changé.
                if let Some(slot) = self.pedal {
                    self.compared.remove(&slot);
                }
                if let Some(editor) = &mut self.editor {
                    editor.forget_pedal();
                }
            }
            Err(e) => self.status = format!("Erreur : {e:#}"),
        }
    }

    /// La pédale ne donne pas son motif : on part du premier.
    fn drum_pattern(&mut self, step: i8) {
        let next = self
            .pattern
            .map_or(0, |p| (p as i8 + step).rem_euclid(10) as u8);
        match Device::open().and_then(|mut dev| dev.drum_pattern(next)) {
            Ok(()) => {
                self.pattern = Some(next);
                self.status = format!("Batterie : motif {}/10", next + 1);
            }
            Err(e) => self.status = format!("Erreur : {e:#}"),
        }
    }

    /// Par pas de 5, en partant de 50 faute de connaître celui de la pédale.
    fn drum_volume(&mut self, step: i8) {
        let next = (self.volume.unwrap_or(50) as i8 + 5 * step).clamp(0, 100) as u8;
        match Device::open().and_then(|mut dev| dev.drum_volume(next)) {
            Ok(()) => {
                self.volume = Some(next);
                self.status = format!("Batterie : volume {next}");
            }
            Err(e) => self.status = format!("Erreur : {e:#}"),
        }
    }

    fn toggle_drum(&mut self) {
        let on = !self.drum;
        match Device::open().and_then(|mut dev| dev.drum(on)) {
            Ok(()) => {
                self.drum = on;
                self.status = if on {
                    "Batterie lancée ; d pour l'arrêter".into()
                } else {
                    "Batterie arrêtée".into()
                };
            }
            Err(e) => self.status = format!("Erreur : {e:#}"),
        }
    }

    fn toggle_tuner(&mut self) {
        let on = !self.tuner;
        match Device::open().and_then(|mut dev| dev.tuner(on)) {
            Ok(()) => {
                self.tuner = on;
                self.status = if on {
                    "Accordeur ouvert ; t pour le fermer".into()
                } else {
                    "Accordeur fermé".into()
                };
            }
            Err(e) => self.status = format!("Erreur : {e:#}"),
        }
    }

    fn verify(&mut self, slots: Vec<u8>) {
        for slot in &slots {
            self.compared.remove(slot);
        }
        let dir = self.dir.clone();
        self.status = "Vérification…".into();
        self.spawn(move |tx, cancel| ops::verify(&dir, &slots, cancel, &mut forward(tx)));
    }

    /// Comparaison encore valable : le fichier n'a pas changé depuis.
    fn comparison(&self, slot: u8) -> Option<&Comparison> {
        self.compared
            .get(&slot)
            .filter(|c| c.date == modified(&ops::file_path(&self.dir, slot)))
    }

    /// Vert : pédale identique au fichier, jaune : différente. Pas de couleur
    /// si le patch n'a pas été comparé ou si le fichier a changé depuis.
    fn color(&self, slot: u8) -> Style {
        match self.comparison(slot) {
            Some(c) => Style::new().fg(if c.same { Color::Green } else { Color::Yellow }),
            None => Style::new(),
        }
    }

    /// `=` : identique à named/<nom>.yml, `≠` : différent, `?` : pas de fichier.
    fn named_mark(&self, slot: u8) -> char {
        match self.comparison(slot).map(|c| c.named) {
            Some(Named::Same) => '=',
            Some(Named::Differs) => '≠',
            Some(Named::Missing) => '?',
            Some(Named::Unnamed) | None => ' ',
        }
    }

    /// Ouvre le détail : depuis le fichier s'il existe, sinon depuis la pédale.
    fn show(&mut self) {
        let slot = self.list.selected().unwrap_or(0) as u8;
        let path = ops::file_path(&self.dir, slot);
        if path.exists() {
            match ops::load(&self.dir, slot) {
                Ok(patch) => {
                    self.editor = Some(Editor::new(Box::new(patch), "fichier".into(), &self.dir))
                }
                Err(e) => self.status = format!("Erreur : {e:#}"),
            }
        } else if !self.busy {
            self.read_from_pedal(slot);
        }
    }

    fn read_from_pedal(&mut self, slot: u8) {
        self.status = format!("Lecture du patch {slot:02}…");
        self.spawn(move |tx, _| {
            let _ = tx.send(Message::Detail(Box::new(ops::read(slot)?)));
            Ok(format!("Patch {slot:02} lu sur la pédale"))
        });
    }

    /// Enregistre le patch édité ; `import` demande ensuite à l'envoyer.
    fn save(&mut self, import: bool) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let slot = editor.patch.numero;
        let result = editor
            .patch
            .encode()
            .and_then(|_| ops::save(&self.dir, &editor.patch));
        match result {
            Ok(()) => {
                editor.saved("fichier".into());
                self.status = format!("Enregistré : {}", ops::file_path(&self.dir, slot).display());
                if import && !self.busy {
                    editor.forget_pedal();
                    self.start(Action::Import, vec![slot]);
                }
            }
            Err(e) => self.status = format!("Erreur : {e:#}"),
        }
    }

    /// Demande confirmation avant d'écraser des fichiers ou tous les patches.
    fn request(&mut self, action: Action, all: bool) {
        let selected = self.list.selected().unwrap_or(0) as u8;
        let mut slots: Vec<u8> = if all {
            (0..100).collect()
        } else {
            vec![selected]
        };
        let exists = |n: u8| ops::file_path(&self.dir, n).exists();
        match action {
            Action::Export if !slots.iter().any(|&n| exists(n)) => self.start(action, slots),
            Action::Export => self.confirm = Some((action, slots)),
            Action::SaveNamed => {}
            Action::Import => {
                slots.retain(|&n| exists(n));
                if slots.is_empty() {
                    self.status = "Aucun fichier à envoyer à la pédale".into();
                } else {
                    // Un seul patch part sans question : il est sauvegardé avant.
                    if all {
                        self.confirm = Some((action, slots));
                    } else {
                        self.start(action, slots);
                    }
                }
            }
        }
    }

    /// Sélectionne sur la pédale le patch choisi dans la liste, une fois le
    /// curseur arrêté, pour ne pas la saturer pendant le défilement.
    fn follow_cursor(&mut self) {
        let slot = self.list.selected().unwrap_or(0).min(99) as u8;
        let settled = self.moved.elapsed() >= Duration::from_millis(250);
        if self.busy || !settled || self.pedal.is_none_or(|current| current == slot) {
            return;
        }
        match Device::open().and_then(|mut dev| dev.request_select(slot)) {
            Ok(()) => self.pedal = Some(slot),
            Err(e) => {
                self.pedal = None;
                self.status = format!("Erreur : {e:#}");
            }
        }
    }

    fn pick(&mut self) {
        match library::list(&self.dir) {
            Ok(files) if !files.is_empty() => {
                let slot = self.list.selected().unwrap_or(0).min(99) as u8;
                let state = ListState::default().with_selected(Some(0));
                self.picker = Some((files, state, slot));
            }
            Ok(_) => self.status = "Aucun patch nommé : lancez « gp50 named »".into(),
            Err(e) => self.status = format!("Erreur : {e:#} (lancez « gp50 named »)"),
        }
    }

    fn picker_key(&mut self, code: KeyCode) {
        let Some((files, state, slot)) = &mut self.picker else {
            return;
        };
        match code {
            KeyCode::Up | KeyCode::Char('k') => state.select_previous(),
            KeyCode::Down | KeyCode::Char('j') => state.select_next(),
            KeyCode::PageUp => state.scroll_up_by(10),
            KeyCode::PageDown => state.scroll_down_by(10),
            KeyCode::Enter => {
                let at = state.selected().unwrap_or(0).min(files.len() - 1);
                let slot = *slot;
                self.status = match library::assign(&files[at], &self.dir, slot) {
                    Ok(()) => format!(
                        "{} affecté à {slot:02} dans le fichier ; i : 💻→🎸",
                        library_name(&files[at])
                    ),
                    Err(e) => format!("Erreur : {e:#}"),
                };
                self.picker = None;
            }
            KeyCode::Esc | KeyCode::Backspace | KeyCode::Char('q') => self.picker = None,
            _ => {}
        }
    }

    /// Enregistre `NN.yml` dans `named/`, puis met la marque à jour.
    fn save_named(&mut self, slot: u8, overwrite: bool) {
        match library::save_named(&self.dir, slot, overwrite) {
            Ok(Some(path)) => {
                self.status = format!("Enregistré : {}", path.display());
                self.verify(vec![slot]);
            }
            Ok(None) => self.confirm = Some((Action::SaveNamed, vec![slot])),
            Err(e) => self.status = format!("Erreur : {e:#}"),
        }
    }

    /// Retourne false pour quitter.
    fn key(&mut self, code: KeyCode) -> bool {
        if let Some((action, slots)) = self.confirm.take() {
            if matches!(code, KeyCode::Char('o' | 'y')) {
                match action {
                    Action::SaveNamed => self.save_named(slots[0], true),
                    _ => {
                        if self.editor.is_some() && matches!(action, Action::Export) {
                            self.reload = slots.first().copied();
                        }
                        self.start(action, slots);
                    }
                }
            } else {
                self.status = "Annulé".into();
            }
            return true;
        }
        if self.picker.is_some() {
            self.picker_key(code);
            return true;
        }
        if let Some(editor) = &mut self.editor {
            let slot = editor.patch.numero;
            match editor.key(code) {
                Outcome::Stay => {}
                Outcome::Close => {
                    self.editor = None;
                    // Recolorer le patch qu'on vient de quitter.
                    if !self.busy && ops::file_path(&self.dir, slot).exists() {
                        self.verify(vec![slot]);
                    }
                }
                Outcome::Quit => return self.busy,
                Outcome::Reload if !self.busy => self.read_from_pedal(slot),
                Outcome::Reload => {}
                Outcome::Export if !self.busy => {
                    self.confirm = Some((Action::Export, vec![slot]));
                }
                Outcome::Export => {}
                Outcome::Tuner if !self.busy => self.toggle_tuner(),
                Outcome::Tuner => {}
                Outcome::Drum if !self.busy => self.toggle_drum(),
                Outcome::Drum => {}
                Outcome::DrumPattern(step) if !self.busy => self.drum_pattern(step),
                Outcome::DrumPattern(_) => {}
                Outcome::DrumVolume(step) if !self.busy => self.drum_volume(step),
                Outcome::DrumVolume(_) => {}
                Outcome::Press(button) if !self.busy => self.press(button),
                Outcome::Press(_) => {}
                Outcome::Save { import } => self.save(import),
            }
            return true;
        }
        match code {
            KeyCode::Enter => self.show(),
            KeyCode::Up | KeyCode::Char('k') => self.list.select_previous(),
            KeyCode::Down | KeyCode::Char('j') => self.list.select_next(),
            KeyCode::PageUp => self.list.scroll_up_by(10),
            KeyCode::PageDown => self.list.scroll_down_by(10),
            KeyCode::Home => self.list.select_first(),
            KeyCode::End => self.list.select(Some(99)),
            KeyCode::Char('q') | KeyCode::Esc if self.busy => {
                // Attendre la fin du patch en cours avant de quitter.
                self.cancel.store(true, Ordering::Relaxed);
                self.quitting = code == KeyCode::Char('q');
            }
            KeyCode::Char('q') => return false,
            KeyCode::Char('r') if !self.busy => {
                self.compared.clear();
                self.marks.clear();
                self.refresh();
            }
            KeyCode::Char('v') if !self.busy => {
                self.verify(vec![self.list.selected().unwrap_or(0).min(99) as u8])
            }
            KeyCode::Char('a') if !self.busy => self.pick(),
            KeyCode::Char('n') if !self.busy => {
                self.save_named(self.list.selected().unwrap_or(0).min(99) as u8, false)
            }
            KeyCode::Char('w') if !self.busy => self.verify((0..100).collect()),
            KeyCode::Char('t') if !self.busy => self.toggle_tuner(),
            KeyCode::Char('d') if !self.busy => self.toggle_drum(),
            KeyCode::Char('m') if !self.busy => self.drum_pattern(1),
            KeyCode::Char('M') if !self.busy => self.drum_pattern(-1),
            KeyCode::Char('+' | '=') if !self.busy => self.drum_volume(1),
            KeyCode::Char('-') if !self.busy => self.drum_volume(-1),
            KeyCode::Char('1') if !self.busy => self.press(0),
            KeyCode::Char('2') if !self.busy => self.press(1),
            KeyCode::Char('e') if !self.busy => self.request(Action::Export, false),
            KeyCode::Char('E') if !self.busy => self.request(Action::Export, true),
            KeyCode::Char('i') if !self.busy => self.request(Action::Import, false),
            KeyCode::Char('I') if !self.busy => self.request(Action::Import, true),
            _ => {}
        }
        true
    }

    fn draw(&mut self, frame: &mut Frame) {
        let [list_area, status_area, help_area] = Layout::vertical([
            Constraint::Min(3),
            Constraint::Length(4),
            // Deux lignes : l'aide ne tient pas sur une dans un terminal étroit.
            Constraint::Length(2),
        ])
        .areas(frame.area());
        let status = match &self.confirm {
            Some((Action::Export, slots)) => format!(
                "🎸→💻 Copier {} patch(es) de la pédale vers le laptop, en remplaçant les fichiers ? (o/n)",
                slots.len()
            ),
            Some((Action::Import, slots)) => format!(
                "💻→🎸 Écraser {} patch(es) sur la pédale ? Les modifications non enregistrées seront perdues. (o/n)",
                slots.len()
            ),
            Some((Action::SaveNamed, _)) => {
                "Remplacer le patch nommé existant, au contenu différent ? (o/n)".to_string()
            }
            None => self
                .editor
                .as_ref()
                .and_then(Editor::prompt)
                .unwrap_or(&self.status)
                .to_string(),
        };
        frame.render_widget(
            Paragraph::new(status)
                .wrap(Wrap { trim: true })
                .block(Block::bordered()),
            status_area,
        );
        if let Some(editor) = &self.editor {
            editor.draw(frame, list_area);
            frame.render_widget(
                Paragraph::new(editor.help()).wrap(Wrap { trim: true }),
                help_area,
            );
            return;
        }
        if let Some((files, state, slot)) = &mut self.picker {
            let title = format!(" Affecter à {slot:02} (remplace {slot:02}.yml) ");
            let list = List::new(files.iter().map(|f| ListItem::new(library_name(f))))
                .block(Block::bordered().title(title))
                .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
            frame.render_stateful_widget(list, list_area, state);
            frame.render_widget(
                Paragraph::new("Entrée : affecter  Échap : annuler"),
                help_area,
            );
            return;
        }
        let items: Vec<ListItem> = (0..100u8)
            .map(|n| {
                let name = self.names.get(n as usize).map_or("", String::as_str);
                let file = if ops::file_path(&self.dir, n).exists() {
                    "yml"
                } else {
                    ""
                };
                let mark = self.marks.get(&n).copied().unwrap_or(' ');
                // La ligne choisie n'est en fond coloré que sur le nom.
                let color = self.color(n);
                let name_style = if self.list.selected() == Some(usize::from(n)) {
                    color.add_modifier(Modifier::REVERSED)
                } else {
                    color
                };
                ListItem::new(Line::from(vec![
                    Span::styled(format!("{n:02}  "), color),
                    Span::styled(format!("{name:<16}"), name_style),
                    Span::styled(format!("  {file:<3} {mark} "), color),
                    match self.named_mark(n) {
                        '≠' => Span::styled("≠", Style::new().fg(Color::Red)),
                        other => Span::styled(other.to_string(), color),
                    },
                ]))
            })
            .collect();
        let title = format!(
            " GP-50 — gp50 {} — dossier {} ",
            env!("CARGO_PKG_VERSION"),
            self.dir.display()
        );
        let list = List::new(items).block(Block::bordered().title(title));
        frame.render_stateful_widget(list, list_area, &mut self.list);

        let help = if self.busy {
            "Échap : interrompre   q : interrompre et quitter"
        } else {
            "Entrée:détail e/E:🎸→💻 i/I:💻→🎸 a:affecter n:nommer v/w:vérifier r:relire t:accord 1/2:A/B d:batterie m/M:motif +/-:volume q:quitter"
        };
        frame.render_widget(Paragraph::new(help).wrap(Wrap { trim: true }), help_area);
    }

    fn run(mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        self.refresh();
        loop {
            while let Ok(message) = self.rx.try_recv() {
                match message {
                    Message::Names(names, current) => {
                        self.names = names;
                        self.list.select(Some(current as usize));
                        self.pedal = Some(current);
                    }
                    Message::Detail(patch) => {
                        // Ne pas écraser des modifications en cours.
                        if !self.editor.as_ref().is_some_and(|e| e.dirty) {
                            self.editor = Some(Editor::new(patch, "pédale".into(), &self.dir));
                        }
                    }
                    Message::Pedal(patch) => {
                        if let Some(editor) = &mut self.editor
                            && editor.patch.numero == patch.numero
                        {
                            editor.set_pedal(patch);
                        }
                    }
                    Message::Compared(slot, same, named) => {
                        let date = modified(&ops::file_path(&self.dir, slot));
                        self.compared.insert(slot, Comparison { same, named, date });
                    }
                    Message::Git(marks) => self.marks = marks.unwrap_or_default(),
                    Message::Progress(line) => self.status = line,
                    Message::Finished(text) => {
                        self.busy = false;
                        // Montrer le fichier qui vient d'être copié de la pédale.
                        if let Some(slot) = self.reload.take()
                            && !text.starts_with("Erreur")
                            && self.editor.is_some()
                            && let Ok(patch) = ops::load(&self.dir, slot)
                        {
                            self.editor =
                                Some(Editor::new(Box::new(patch), "fichier".into(), &self.dir));
                        }
                        self.status = text;
                        if self.quitting {
                            return Ok(());
                        }
                        if let Some(slot) = self.pedal
                            && std::mem::take(&mut self.verify_at_start)
                            && ops::file_path(&self.dir, slot).exists()
                        {
                            self.verify(vec![slot]);
                        }
                    }
                }
            }
            self.follow_cursor();
            self.compare_with_pedal();
            terminal.draw(|frame| self.draw(frame))?;
            if event::poll(Duration::from_millis(100))?
                && let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                let before = self.list.selected();
                if !self.key(key.code) {
                    return Ok(());
                }
                if self.list.selected() != before {
                    self.moved = Instant::now();
                }
            }
        }
    }
}

pub fn run(dir: PathBuf) -> Result<()> {
    let (tx, rx) = channel();
    let app = App {
        dir,
        names: Vec::new(),
        list: ListState::default().with_selected(Some(0)),
        status: String::new(),
        busy: false,
        quitting: false,
        verify_at_start: true,
        reload: None,
        tuner: false,
        drum: false,
        pattern: None,
        volume: None,
        confirm: None,
        editor: None,
        picker: None,
        compared: HashMap::new(),
        pedal: None,
        marks: git::Marks::new(),
        moved: Instant::now(),
        cancel: Arc::new(AtomicBool::new(false)),
        tx,
        rx,
    };
    let mut terminal = ratatui::init();
    let result = app.run(&mut terminal);
    ratatui::restore();
    result
}
