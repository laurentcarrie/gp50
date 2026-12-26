//! Export et import de patches entre la pédale et un dossier de fichiers YAML.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};

use crate::device::Device;
use crate::patch::Patch;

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
    let restored = dev.select(initial);
    let value = result?;
    restored?;
    Ok(value)
}

pub fn export(
    dir: &Path,
    slots: &[u8],
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(String),
) -> Result<String> {
    let mut dev = Device::open()?;
    let names = dev.names()?;
    keeping_selection(&mut dev, |dev| {
        for (done, &slot) in slots.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Ok(format!("Export interrompu après {done} patch(es)"));
            }
            progress(format!(
                "Export du patch {slot:02} ({}/{})",
                done + 1,
                slots.len()
            ));
            dev.select(slot)?;
            let patch = Patch::decode(slot, &names[slot as usize], &dev.body()?)?;
            save(dir, &patch)?;
        }
        Ok(format!(
            "{} patch(es) exporté(s) dans {}",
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
        dev.select(slot)?;
        Patch::decode(slot, &names[slot as usize], &dev.body()?)
    })
}

/// Tous les fichiers sont validés avant la première écriture. Chaque patch de la
/// pédale est sauvegardé dans `dir/sauvegardes/<date>` avant d'être écrasé.
pub fn import(
    dir: &Path,
    slots: &[u8],
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(String),
) -> Result<String> {
    ensure!(
        !slots.is_empty(),
        "aucun fichier à importer dans {}",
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
                return Ok(format!("Import interrompu après {done} patch(es)"));
            }
            progress(format!(
                "Import du patch {slot:02} ({}/{})",
                done + 1,
                patches.len()
            ));
            let names = dev.names()?;
            dev.select(slot)?;
            let old_name = names[slot as usize];
            let old_body = dev.body()?;
            save(&backup, &Patch::decode(slot, &old_name, &old_body)?)?;
            if old_name == *name && old_body == *body {
                continue;
            }
            dev.write_patch(slot, name, body)?;

            // Changer de patch force la pédale à relire l'emplacement écrit.
            dev.select((slot + 1) % 100)?;
            dev.select(slot)?;
            if dev.body()? != *body || dev.names()?[slot as usize] != *name {
                bail!(
                    "patch {slot:02} : la relecture diffère du fichier. Ancienne version dans {}",
                    backup.display()
                );
            }
        }
        Ok(format!(
            "{} patch(es) importé(s), sauvegarde dans {}",
            patches.len(),
            backup.display()
        ))
    })
}
