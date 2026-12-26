//! Patches rangés par nom dans `named/`, pour les affecter à un emplacement.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

use crate::ops;
use crate::patch::Patch;

/// Nom des emplacements que la pédale n'a jamais personnalisés.
const DEFAULT_NAME: &str = "GP-50";

/// Le dossier `named` est à côté de celui des patches.
pub fn named_dir(dir: &Path) -> PathBuf {
    dir.with_file_name("named")
}

/// Nom de fichier pour un nom de patch : les séparateurs de chemin, les
/// caractères de contrôle et un point initial deviennent « _ ».
pub fn file_name(name: &str) -> String {
    let mut file: String = name
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    if file.is_empty() || file.starts_with('.') {
        file.insert(0, '_');
    }
    file + ".yml"
}

pub struct Duplicate {
    pub name: String,
    pub kept: u8,
    pub ignored: u8,
    /// Les deux patches n'ont pas le même contenu.
    pub differs: bool,
}

/// Copie dans `named/` chaque patch de `dir` qui a un nom. À nom égal, le plus
/// petit numéro gagne. Retourne le nombre de fichiers écrits et les doublons.
pub fn collect(dir: &Path) -> Result<(usize, Vec<Duplicate>)> {
    let mut kept: BTreeMap<String, Patch> = BTreeMap::new();
    let mut duplicates = Vec::new();
    for slot in (0..100).filter(|&n| ops::file_path(dir, n).exists()) {
        let patch = ops::load(dir, slot)?;
        if patch.nom == DEFAULT_NAME {
            continue;
        }
        let file = file_name(&patch.nom);
        match kept.get(&file) {
            Some(first) => duplicates.push(Duplicate {
                name: patch.nom.clone(),
                kept: first.numero,
                ignored: slot,
                differs: first.encode()? != patch.encode()?,
            }),
            None => {
                kept.insert(file, patch);
            }
        }
    }
    let named = named_dir(dir);
    fs::create_dir_all(&named)?;
    for (file, patch) in &kept {
        let path = named.join(file);
        fs::write(&path, serde_yaml_ng::to_string(patch)?)
            .with_context(|| format!("écriture de {}", path.display()))?;
    }
    Ok((kept.len(), duplicates))
}

/// Fichiers disponibles dans `named/`, triés par nom.
pub fn list(dir: &Path) -> Result<Vec<PathBuf>> {
    let named = named_dir(dir);
    let entries =
        fs::read_dir(&named).with_context(|| format!("lecture de {}", named.display()))?;
    let mut files = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "yml") {
            files.push(path);
        }
    }
    files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    Ok(files)
}

/// Écrit le patch nommé dans le fichier de l'emplacement `slot`.
pub fn assign(file: &Path, dir: &Path, slot: u8) -> Result<()> {
    let text =
        fs::read_to_string(file).with_context(|| format!("lecture de {}", file.display()))?;
    let mut patch: Patch =
        serde_yaml_ng::from_str(&text).with_context(|| format!("{}", file.display()))?;
    ensure!(slot < 100, "numéro de patch invalide");
    patch.numero = slot;
    patch
        .encode()
        .with_context(|| format!("{}", file.display()))?;
    ops::save(dir, &patch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(numero: u8, nom: &str) -> Patch {
        let body: [u8; 511] = *include_bytes!("../tests/fixtures/01.bin");
        let mut patch = Patch::decode(numero, &[0; 16], &body).unwrap();
        patch.nom = nom.into();
        patch
    }

    #[test]
    fn named_patches_are_collected_then_assigned() {
        let root = std::env::temp_dir().join(format!("gp50-library-{}", std::process::id()));
        let dir = root.join("patches");
        for (n, name) in [(1, "Solo"), (2, "GP-50"), (3, "Solo"), (4, "=\\/")] {
            ops::save(&dir, &patch(n, name)).unwrap();
        }
        let (written, duplicates) = collect(&dir).unwrap();
        assert_eq!(written, 2);
        assert_eq!(
            (
                duplicates[0].kept,
                duplicates[0].ignored,
                duplicates[0].differs
            ),
            (1, 3, false)
        );
        assert_eq!(list(&dir).unwrap().len(), 2);
        assign(&named_dir(&dir).join("Solo.yml"), &dir, 7).unwrap();
        let assigned = ops::load(&dir, 7).unwrap();
        assert_eq!((assigned.numero, assigned.nom.as_str()), (7, "Solo"));
        fs::remove_dir_all(root).unwrap();
    }
}
