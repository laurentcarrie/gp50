//! Interface ratatui. Les échanges MIDI tournent dans un fil séparé.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use anyhow::Result;
use gp50::device::Device;
use gp50::ops;
use gp50::patch::{Module, Patch, name_to_string};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::widgets::{Block, List, ListItem, ListState, Paragraph, Row, Table, Wrap};
use ratatui::{DefaultTerminal, Frame};

enum Message {
    Names(Vec<String>, u8),
    Progress(String),
    Finished(String),
    Detail(Box<Patch>),
}

#[derive(Clone, Copy)]
enum Action {
    Export,
    Import,
}

struct App {
    dir: PathBuf,
    names: Vec<String>,
    list: ListState,
    status: String,
    busy: bool,
    quitting: bool,
    confirm: Option<(Action, Vec<u8>)>,
    /// Patch affiché en détail, avec son origine.
    detail: Option<(Box<Patch>, String)>,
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
            let mut progress = |line| {
                let _ = tx.send(Message::Progress(line));
            };
            let done = match action {
                Action::Export => ops::export(&dir, &slots, cancel, &mut progress),
                Action::Import => ops::import(&dir, &slots, cancel, &mut progress),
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

    /// Ouvre le détail : depuis le fichier s'il existe, sinon depuis la pédale.
    fn show(&mut self) {
        let slot = self.list.selected().unwrap_or(0) as u8;
        let path = ops::file_path(&self.dir, slot);
        if path.exists() {
            match ops::load(&self.dir, slot) {
                Ok(patch) => {
                    self.detail = Some((Box::new(patch), format!("fichier {}", path.display())))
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

    /// Demande confirmation avant d'écraser un fichier ou un patch.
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
            Action::Import => {
                slots.retain(|&n| exists(n));
                if slots.is_empty() {
                    self.status = "Aucun fichier à importer".into();
                } else {
                    self.confirm = Some((action, slots));
                }
            }
        }
    }

    /// Retourne false pour quitter.
    fn key(&mut self, code: KeyCode) -> bool {
        if let Some((action, slots)) = self.confirm.take() {
            if matches!(code, KeyCode::Char('o' | 'y')) {
                self.start(action, slots);
            } else {
                self.status = "Annulé".into();
            }
            return true;
        }
        if let Some((patch, _)) = &self.detail {
            let slot = patch.numero;
            match code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Backspace => self.detail = None,
                KeyCode::Char('p') if !self.busy => self.read_from_pedal(slot),
                KeyCode::Char('q') if !self.busy => return false,
                _ => {}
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
            KeyCode::Char('r') if !self.busy => self.refresh(),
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
            Constraint::Length(1),
        ])
        .areas(frame.area());
        if let Some((patch, source)) = &self.detail {
            draw_detail(frame, patch, source, list_area);
            frame.render_widget(
                Paragraph::new(self.status.as_str()).block(Block::bordered()),
                status_area,
            );
            let help = "Échap : retour à la liste   p : relire sur la pédale   q : quitter";
            frame.render_widget(Paragraph::new(help), help_area);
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
                ListItem::new(format!("{n:02}  {name:<16}  {file}"))
            })
            .collect();
        let title = format!(
            " GP-50 — gp50 {} — dossier {} ",
            env!("CARGO_PKG_VERSION"),
            self.dir.display()
        );
        let list = List::new(items)
            .block(Block::bordered().title(title))
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        frame.render_stateful_widget(list, list_area, &mut self.list);

        let status = match &self.confirm {
            Some((Action::Export, slots)) => {
                format!(
                    "Exporter {} patch(es) en remplaçant les fichiers existants ? (o/n)",
                    slots.len()
                )
            }
            Some((Action::Import, slots)) => format!(
                "Écraser {} patch(es) sur la pédale ? Les modifications non enregistrées seront perdues. (o/n)",
                slots.len()
            ),
            None => self.status.clone(),
        };
        frame.render_widget(
            Paragraph::new(status)
                .wrap(Wrap { trim: true })
                .block(Block::bordered()),
            status_area,
        );
        let help = if self.busy {
            "Échap : interrompre   q : interrompre et quitter"
        } else {
            "Entrée : détail   e/E : exporter (un/tous)   i/I : importer (un/tous)   r : relire   q : quitter"
        };
        frame.render_widget(Paragraph::new(help), help_area);
    }

    fn run(mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        self.refresh();
        loop {
            while let Ok(message) = self.rx.try_recv() {
                match message {
                    Message::Names(names, current) => {
                        self.names = names;
                        self.list.select(Some(current as usize));
                    }
                    Message::Detail(patch) => self.detail = Some((patch, "pédale".into())),
                    Message::Progress(line) => self.status = line,
                    Message::Finished(text) => {
                        self.status = text;
                        self.busy = false;
                        if self.quitting {
                            return Ok(());
                        }
                    }
                }
            }
            terminal.draw(|frame| self.draw(frame))?;
            if event::poll(Duration::from_millis(100))?
                && let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
                && !self.key(key.code)
            {
                return Ok(());
            }
        }
    }
}

/// Nom de l'effet ; les captures N→S n'ont pas de nom, seulement un emplacement.
fn effect_name(module: &Module) -> String {
    match module.effet.strip_prefix("0x0F") {
        Some(slot) if module.module == "NS" => match u32::from_str_radix(slot, 16) {
            Ok(n) => format!("SnapTone, emplacement {n}"),
            Err(_) => module.effet.clone(),
        },
        _ => module.effet.clone(),
    }
}

/// Liste des modules dans l'ordre de la chaîne.
fn draw_detail(frame: &mut Frame, patch: &Patch, source: &str, area: Rect) {
    let rows = patch.modules.iter().map(|m| {
        let fs = match (m.fs.as_u64(), m.fs.as_str()) {
            (Some(n), _) => n.to_string(),
            (_, other) => other.unwrap_or("?").to_string(),
        };
        let label = if m.module == "NS" { "N→S" } else { &m.module };
        let style = if m.etat == "on" {
            Modifier::BOLD
        } else {
            Modifier::DIM
        };
        Row::new([label.to_string(), effect_name(m), m.etat.clone(), fs])
            .style(Style::new().add_modifier(style))
    });
    let widths = [
        Constraint::Length(6),
        Constraint::Min(16),
        Constraint::Length(5),
        Constraint::Length(4),
    ];
    let title = format!(" {:02}  {} — {source} ", patch.numero, patch.nom);
    let table = Table::new(rows, widths)
        .header(
            Row::new(["Module", "Effet", "État", "FS"])
                .style(Style::new().add_modifier(Modifier::UNDERLINED)),
        )
        .block(Block::bordered().title(title));
    frame.render_widget(table, area);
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
        confirm: None,
        detail: None,
        cancel: Arc::new(AtomicBool::new(false)),
        tx,
        rx,
    };
    let mut terminal = ratatui::init();
    let result = app.run(&mut terminal);
    ratatui::restore();
    result
}
