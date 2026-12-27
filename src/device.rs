//! Liaison MIDI avec la pédale. Une requête à la fois, avec une pause : la
//! GP-50 a une petite file d'entrée et peut se bloquer si on la sature.

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, channel};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};

use crate::protocol::*;

const CLIENT: &str = "gp50";
const PORT_MATCH: &str = "GP-50";

pub struct Device {
    _input: MidiInputConnection<()>,
    output: MidiOutputConnection,
    frames: Receiver<Vec<u8>>,
}

impl Device {
    pub fn open() -> Result<Self> {
        let mut input = MidiInput::new(CLIENT)?;
        input.ignore(Ignore::None);
        let output = MidiOutput::new(CLIENT)?;
        let missing =
            || anyhow!("GP-50 introuvable : vérifiez qu'elle est allumée et branchée en USB");
        let in_port = input
            .ports()
            .into_iter()
            .find(|p| input.port_name(p).is_ok_and(|n| n.contains(PORT_MATCH)))
            .ok_or_else(missing)?;
        let out_port = output
            .ports()
            .into_iter()
            .find(|p| output.port_name(p).is_ok_and(|n| n.contains(PORT_MATCH)))
            .ok_or_else(missing)?;
        let (tx, frames) = channel();
        let mut pending = Vec::new();
        let input = input
            .connect(
                &in_port,
                "gp50-in",
                move |_, bytes, _| {
                    // Un SysEx peut arriver en plusieurs morceaux.
                    for &b in bytes {
                        if b == 0xF0 {
                            pending.clear();
                        }
                        pending.push(b);
                        if b == 0xF7 {
                            let _ = tx.send(std::mem::take(&mut pending));
                        }
                    }
                },
                (),
            )
            .map_err(|e| anyhow!("ouverture de l'entrée MIDI : {e}"))?;
        let output = output
            .connect(&out_port, "gp50-out")
            .map_err(|e| anyhow!("ouverture de la sortie MIDI : {e}"))?;
        Ok(Self {
            _input: input,
            output,
            frames,
        })
    }

    fn drain(&self) {
        while self.frames.try_recv().is_ok() {}
    }

    /// Envoie une demande de lecture et réassemble la réponse de `len` octets
    /// (écho de 2 octets non compris).
    fn read(&mut self, selector: u8, len: usize) -> Result<Vec<u8>> {
        // Une trame de la réponse se perd parfois : on redemande, après une pause.
        let mut result = self.read_once(selector, len);
        for pause in [400, 1000] {
            if result.is_ok() {
                break;
            }
            sleep(Duration::from_millis(pause));
            result = self.read_once(selector, len);
        }
        result
    }

    fn read_once(&mut self, selector: u8, len: usize) -> Result<Vec<u8>> {
        self.drain();
        self.output.send(&read_request(selector))?;
        let mut chunks = BTreeMap::new();
        let deadline = Instant::now() + Duration::from_millis(2500);
        while chunks.values().map(Vec::len).sum::<usize>() < len + 2 {
            let left = deadline.saturating_duration_since(Instant::now());
            let frame = self
                .frames
                .recv_timeout(left)
                .with_context(|| format!("pas de réponse complète (lecture {selector:#04x})"))?;
            if let Some((index, data)) = parse_packet(&frame) {
                chunks.insert(index, data);
            }
        }
        sleep(Duration::from_millis(80));
        let data: Vec<u8> = chunks.into_values().flatten().collect();
        if data.len() != len + 2 || data[0] != 0x12 || data[1] != selector {
            bail!(
                "réponse inattendue à la lecture {selector:#04x} ({} octets)",
                data.len()
            );
        }
        Ok(data[2..].to_vec())
    }

    pub fn current_patch(&mut self) -> Result<u8> {
        Ok(self.read(SEL_CURRENT, 2)?[0])
    }

    pub fn names(&mut self) -> Result<Vec<[u8; NAME_LEN]>> {
        let data = self.read(SEL_NAMES, SLOTS as usize * (4 + NAME_LEN))?;
        let mut names = vec![[0; NAME_LEN]; SLOTS as usize];
        for record in data.as_chunks::<{ 4 + NAME_LEN }>().0 {
            let slot = u32::from_le_bytes(record[..4].try_into()?) as usize;
            let name = names
                .get_mut(slot)
                .context("numéro de patch hors limites")?;
            name.copy_from_slice(&record[4..]);
        }
        Ok(names)
    }

    /// Appuie sur le bouton A (0) ou B (1) : CC 69 et 70.
    pub fn press(&mut self, button: u8) -> Result<()> {
        self.output.send(&[0xB0, 69 + button.min(1), 127])?;
        Ok(())
    }

    /// Lance ou arrête la boîte à rythmes (CC 93).
    pub fn drum(&mut self, on: bool) -> Result<()> {
        self.output.send(&[0xB0, 93, if on { 127 } else { 0 }])?;
        Ok(())
    }

    /// Motif de la boîte à rythmes, de 0 à 9 (CC 94).
    pub fn drum_pattern(&mut self, pattern: u8) -> Result<()> {
        self.output.send(&[0xB0, 94, pattern.min(9)])?;
        Ok(())
    }

    /// Volume de la boîte à rythmes, de 0 à 100 (CC 95).
    pub fn drum_volume(&mut self, volume: u8) -> Result<()> {
        self.output.send(&[0xB0, 95, volume.min(100)])?;
        Ok(())
    }

    /// Ouvre ou ferme l'accordeur (CC 58).
    pub fn tuner(&mut self, on: bool) -> Result<()> {
        self.output.send(&[0xB0, 58, if on { 127 } else { 0 }])?;
        Ok(())
    }

    /// Demande à la pédale de changer de patch, sans attendre.
    pub fn request_select(&mut self, slot: u8) -> Result<()> {
        self.output.send(&[0xB0, 0x00, slot])?;
        Ok(())
    }

    /// Change le patch actif et vérifie que la pédale a suivi.
    pub fn select(&mut self, slot: u8) -> Result<()> {
        for attempt in 1..=3 {
            self.request_select(slot)?;
            sleep(Duration::from_millis(300 * attempt));
            if self.current_patch()? == slot {
                return Ok(());
            }
        }
        bail!("la pédale n'a pas sélectionné le patch {slot:02}")
    }

    /// Contenu du patch actif.
    pub fn body(&mut self) -> Result<[u8; BODY_LEN]> {
        Ok(self
            .read(SEL_BODY, BODY_LEN)?
            .try_into()
            .expect("longueur vérifiée"))
    }

    /// Écrase l'emplacement `slot`.
    pub fn write_patch(
        &mut self,
        slot: u8,
        name: &[u8; NAME_LEN],
        body: &[u8; BODY_LEN],
    ) -> Result<()> {
        self.drain();
        for packet in write_patch_packets(slot, name, body) {
            self.output.send(&packet)?;
            // Attendre l'accusé de réception avant le bloc suivant.
            let _ = self.frames.recv_timeout(Duration::from_millis(150));
        }
        sleep(Duration::from_millis(500));
        Ok(())
    }
}
