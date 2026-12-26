//! Patches rangés par nom dans `named/`, pour les affecter à un emplacement.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

use crate::ops;
use crate::patch::{Patch, name_to_string};
use crate::protocol::{BODY_LEN, NAME_LEN};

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Named {
    /// Patch sans nom (« GP-50 ») et sans fichier : rien à comparer.
    Unnamed,
    /// Patch nommé, mais pas de `named/<nom>.yml`.
    Missing,
    Same,
    /// Fichier différent ou invalide.
    Differs,
}

/// Compare le patch `(name, body)` avec `named/<son nom>.yml`.
pub fn matches_named(dir: &Path, name: &[u8; NAME_LEN], body: &[u8; BODY_LEN]) -> Named {
    let path = named_dir(dir).join(file_name(&name_to_string(name)));
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return if name_to_string(name) == DEFAULT_NAME {
                Named::Unnamed
            } else {
                Named::Missing
            };
        }
        Err(_) => return Named::Differs,
    };
    let same = serde_yaml_ng::from_str::<Patch>(&text)
        .ok()
        .and_then(|patch| patch.encode().ok())
        .is_some_and(|(n, b)| name_to_string(&n) == name_to_string(name) && b == *body);
    if same { Named::Same } else { Named::Differs }
}

/// Copie `NN.yml` vers `named/<nom>.yml`. Sans `overwrite`, un fichier existant
/// au contenu différent n'est pas remplacé et la fonction retourne `None`.
pub fn save_named(dir: &Path, slot: u8, overwrite: bool) -> Result<Option<PathBuf>> {
    let patch = ops::load(dir, slot)?;
    ensure!(
        patch.nom != DEFAULT_NAME && !patch.nom.is_empty(),
        "le patch {slot:02} n'a pas de nom propre"
    );
    let (name, body) = patch.encode()?;
    if !overwrite && matches_named(dir, &name, &body) == Named::Differs {
        return Ok(None);
    }
    let named = named_dir(dir);
    fs::create_dir_all(&named)?;
    let path = named.join(file_name(&patch.nom));
    fs::write(&path, serde_yaml_ng::to_string(&patch)?)
        .with_context(|| format!("écriture de {}", path.display()))?;
    Ok(Some(path))
}

/// Le patch de `named/<name>.yml`, s'il existe et se lit.
pub fn load_named(dir: &Path, name: &str) -> Option<Patch> {
    let text = fs::read_to_string(named_dir(dir).join(file_name(name))).ok()?;
    serde_yaml_ng::from_str(&text).ok()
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
        let (name, body) = assigned.encode().unwrap();
        assert_eq!(matches_named(&dir, &name, &body), Named::Same);
        let mut other = body;
        other[300] ^= 1;
        assert_eq!(matches_named(&dir, &name, &other), Named::Differs);
        assert_eq!(matches_named(&dir, &[0; NAME_LEN], &body), Named::Missing);
        let mut unnamed = [0; NAME_LEN];
        unnamed[..5].copy_from_slice(b"GP-50");
        assert_eq!(matches_named(&dir, &unnamed, &body), Named::Unnamed);
        let mut edited = patch(8, "Solo");
        edited.volume = 12;
        ops::save(&dir, &edited).unwrap();
        assert!(save_named(&dir, 8, false).unwrap().is_none());
        assert!(save_named(&dir, 8, true).unwrap().is_some());
        ops::save(&dir, &patch(9, "GP-50")).unwrap();
        assert!(save_named(&dir, 9, true).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
