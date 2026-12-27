//! Export et import de patches entre la pédale et un dossier de fichiers YAML.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};

use crate::device::Device;
use crate::git;
use crate::library;
use crate::patch::{Patch, name_to_string};

const WRITE_ATTEMPTS: u32 = 3;

pub enum Event {
    Status(String),
    /// Résultat d'une comparaison : le patch de la pédale est-il celui du fichier ?
    Compared {
        slot: u8,
        same: bool,
        /// Comparaison avec `named/<nom>.yml`.
        named: library::Named,
    },
    /// État git des fichiers, `None` si le dossier n'est pas suivi.
    Git(Option<git::Marks>),
}

pub fn file_path(dir: &Path, slot: u8) -> PathBuf {
    dir.join(format!("{slot:02}.yml"))
}

pub fn save(dir: &Path, patch: &Patch) -> Result<()> {
    fs::create_dir_all(dir)?;
    let path = file_path(dir, patch.numero);
    let tmp = path.with_extension("yml.tmp");
    fs::write(&tmp, serde_yaml_ng::to_string(patch)?)?;
    fs::rename(&tmp, &path).with_context(|| format!("écriture de {}", path.display()))
}

pub fn load(dir: &Path, slot: u8) -> Result<Patch> {
    let path = file_path(dir, slot);
    let text =
        fs::read_to_string(&path).with_context(|| format!("lecture de {}", path.display()))?;
    let patch: Patch =
        serde_yaml_ng::from_str(&text).with_context(|| format!("{}", path.display()))?;
    ensure!(
        patch.numero == slot,
        "{} : le champ numero ({}) ne correspond pas au nom du fichier",
        path.display(),
        patch.numero
    );
    Ok(patch)
}

/// Exécute `action` puis resélectionne le patch qui était actif.
fn keeping_selection<T>(
    dev: &mut Device,
    action: impl FnOnce(&mut Device) -> Result<T>,
) -> Result<T> {
    let initial = dev.current_patch()?;
    let result = action(dev);
    // Resélectionner le patch actif le rechargerait pour rien.
    let restored = match dev.current_patch() {
        Ok(current) if current == initial => Ok(()),
        _ => dev.select(initial),
    };
    let value = result?;
    restored?;
    Ok(value)
}

pub fn export(
    dir: &Path,
    slots: &[u8],
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Event),
) -> Result<String> {
    let mut dev = Device::open()?;
    let names = dev.names()?;
    keeping_selection(&mut dev, |dev| {
        for (done, &slot) in slots.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Ok(format!("🎸→💻 interrompu après {done} patch(es)"));
            }
            progress(Event::Status(format!(
                "🎸→💻 pédale vers laptop : patch {slot:02} ({}/{})",
                done + 1,
                slots.len()
            )));
            // Ne pas recharger le patch actif : on perdrait ses réglages en cours.
            if dev.current_patch()? != slot {
                dev.select(slot)?;
            }
            let name = names[slot as usize];
            let body = dev.body()?;
            save(dir, &Patch::decode(slot, &name, &body)?)?;
            let named = library::matches_named(dir, &name, &body);
            progress(Event::Compared {
                slot,
                same: true,
                named,
            });
        }
        Ok(format!(
            "{} patch(es) copié(s) 🎸→💻 dans {}",
            slots.len(),
            dir.display()
        ))
    })
}

/// Lit un patch sur la pédale, sans écrire de fichier.
pub fn read(slot: u8) -> Result<Patch> {
    let mut dev = Device::open()?;
    let names = dev.names()?;
    keeping_selection(&mut dev, |dev| {
        if dev.current_patch()? != slot {
            dev.select(slot)?;
        }
        Patch::decode(slot, &names[slot as usize], &dev.body()?)
    })
}

/// Compare les fichiers présents parmi `slots` avec la pédale, sans rien écrire.
pub fn verify(
    dir: &Path,
    slots: &[u8],
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Event),
) -> Result<String> {
    let slots: Vec<u8> = slots
        .iter()
        .copied()
        .filter(|&n| file_path(dir, n).exists())
        .collect();
    ensure!(
        !slots.is_empty(),
        "aucun fichier à vérifier dans {}",
        dir.display()
    );
    let marks = git::marks(dir);
    let unversioned = marks.is_none();
    progress(Event::Git(marks));
    let mut dev = Device::open()?;
    let names = dev.names()?;
    keeping_selection(&mut dev, |dev| {
        let (mut different, mut unlike_named, mut invalid) = (0, 0, Vec::new());
        for (done, &slot) in slots.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Ok(format!("Vérification interrompue après {done} patch(es)"));
            }
            progress(Event::Status(format!(
                "Vérification du patch {slot:02} ({}/{})",
                done + 1,
                slots.len()
            )));
            // Un fichier illisible ne doit pas arrêter la vérification.
            // Le patch actif se lit tel quel : le resélectionner effacerait les
            // modifications non enregistrées sur la pédale.
            if dev.current_patch()? != slot {
                dev.select(slot)?;
            }
            let name = names[slot as usize];
            let body = dev.body()?;
            let same = match load(dir, slot).and_then(|p| p.encode()) {
                Ok((n, b)) => name_to_string(&n) == name_to_string(&name) && b == body,
                Err(e) => {
                    invalid.push(format!("{slot:02} : {e:#}"));
                    false
                }
            };
            let named = library::matches_named(dir, &name, &body);
            different += usize::from(!same);
            unlike_named += usize::from(named == library::Named::Differs);
            progress(Event::Compared { slot, same, named });
        }
        let mut report = format!(
            "{} patch(es) vérifié(s), {different} différent(s)",
            slots.len()
        );
        if unlike_named > 0 {
            report += &format!(" ; {unlike_named} différent(s) de named/");
        }
        if unversioned {
            report += " ; dossier non suivi par git";
        }
        if let Some(first) = invalid.first() {
            report += &format!(" ; {} fichier(s) invalide(s), dont {first}", invalid.len());
        }
        Ok(report)
    })
}

/// Tous les fichiers sont validés avant la première écriture. Chaque patch de la
/// pédale est sauvegardé dans `dir/sauvegardes/<date>` avant d'être écrasé.
pub fn import(
    dir: &Path,
    slots: &[u8],
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Event),
) -> Result<String> {
    ensure!(
        !slots.is_empty(),
        "aucun fichier à envoyer à la pédale dans {}",
        dir.display()
    );
    let patches = slots
        .iter()
        .map(|&slot| {
            let patch = load(dir, slot)?;
            let encoded = patch
                .encode()
                .with_context(|| format!("{}", file_path(dir, slot).display()))?;
            Ok((slot, encoded))
        })
        .collect::<Result<Vec<_>>>()?;

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let backup = dir.join("sauvegardes").join(stamp.to_string());
    let mut dev = Device::open()?;
    keeping_selection(&mut dev, |dev| {
        for (done, (slot, (name, body))) in patches.iter().enumerate() {
            let slot = *slot;
            if cancel.load(Ordering::Relaxed) {
                return Ok(format!("💻→🎸 interrompu après {done} patch(es)"));
            }
            progress(Event::Status(format!(
                "💻→🎸 laptop vers pédale : patch {slot:02} ({}/{})",
                done + 1,
                patches.len()
            )));
            let names = dev.names()?;
            dev.select(slot)?;
            let old_name = names[slot as usize];
            let old_body = dev.body()?;
            save(&backup, &Patch::decode(slot, &old_name, &old_body)?)?;
            if old_name == *name && old_body == *body {
                let named = library::matches_named(dir, name, body);
                progress(Event::Compared {
                    slot,
                    same: true,
                    named,
                });
                continue;
            }
            // Une trame se perd parfois et la pédale ignore alors l'écriture :
            // on relit, et on recommence si besoin.
            let mut written = false;
            for attempt in 1..=WRITE_ATTEMPTS {
                if attempt > 1 {
                    progress(Event::Status(format!(
                        "Patch {slot:02} : nouvel essai d'écriture ({attempt}/{WRITE_ATTEMPTS})"
                    )));
                }
                dev.write_patch(slot, name, body)?;
                // Changer de patch force la pédale à relire l'emplacement écrit.
                dev.select((slot + 1) % 100)?;
                dev.select(slot)?;
                written = dev.body()? == *body && dev.names()?[slot as usize] == *name;
                if written {
                    break;
                }
            }
            if !written {
                bail!(
                    "patch {slot:02} : la relecture diffère du fichier après {WRITE_ATTEMPTS} essais. \
                     Ancienne version dans {}",
                    backup.display()
                );
            }
            let named = library::matches_named(dir, name, body);
            progress(Event::Compared {
                slot,
                same: true,
                named,
            });
        }
        Ok(format!(
            "{} patch(es) envoyé(s) 💻→🎸, sauvegarde dans {}",
            patches.len(),
            backup.display()
        ))
    })
}
