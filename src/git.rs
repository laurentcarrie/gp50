//! État des fichiers de patch par rapport à git.

use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Output};

/// Patch modifié depuis le dernier commit, ou nouveau.
pub type Marks = HashMap<u8, char>;

fn git(dir: &Path, args: &[&str]) -> Option<Output> {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()
}

/// `None` si le dossier n'est pas suivi par git : hors dépôt ou ignoré.
pub fn marks(dir: &Path) -> Option<Marks> {
    // check-ignore sort avec 1 quand le fichier n'est pas ignoré.
    if git(dir, &["check-ignore", "-q", "00.yml"])?.status.code() != Some(1) {
        return None;
    }
    // Le motif sans « / » écarte les sauvegardes des sous-dossiers.
    let args = [
        "status",
        "--porcelain",
        "-z",
        "-uall",
        "--no-renames",
        "--",
        ":(glob)*.yml",
    ];
    let output = git(dir, &args)?;
    output
        .status
        .success()
        .then(|| parse(&String::from_utf8_lossy(&output.stdout)))
}

/// Contenu du fichier au dernier commit, s'il y figure.
pub fn committed(dir: &Path, name: &str) -> Option<String> {
    let output = git(dir, &["show", &format!("HEAD:./{name}")])?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Entrées `XY chemin` séparées par des octets nuls.
fn parse(status: &str) -> Marks {
    status
        .split('\0')
        .filter_map(|entry| {
            let (code, path) = entry.split_at_checked(3)?;
            let name = path.rsplit('/').next()?.strip_suffix(".yml")?;
            let slot = name.parse().ok().filter(|&n| n < 100 && name.len() == 2)?;
            let new = code.starts_with("??") || code.starts_with('A');
            Some((slot, if new { '?' } else { 'M' }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_output_is_parsed() {
        let marks = parse(" M patches/03.yml\0?? patches/07.yml\0M  12.yml\0?? notes.yml\0");
        assert_eq!(marks, Marks::from([(3, 'M'), (7, '?'), (12, 'M')]));
    }
}
