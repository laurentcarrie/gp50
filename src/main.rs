mod editor;
mod ui;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use anyhow::{Result, bail};
use gp50::ops;

const USAGE: &str = "usage :
  gp50 [-d DOSSIER]                    interface interactive
  gp50 [-d DOSSIER] export [NUMERO]    exporte un patch, ou les 100
  gp50 [-d DOSSIER] import [NUMERO]    importe un patch, ou tous les fichiers présents
DOSSIER vaut « patches » par défaut.";

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut dir = PathBuf::from("patches");
    if args.first().is_some_and(|a| a == "-d") {
        if args.len() < 2 {
            bail!(USAGE);
        }
        dir = args.remove(1).into();
        args.remove(0);
    }
    if args.first().is_some_and(|a| a == "-V" || a == "--version") {
        println!("gp50 {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let Some(command) = args.first() else {
        return ui::run(dir);
    };
    let slot = match args.get(1) {
        Some(n) => match n.parse::<u8>() {
            Ok(n) if n < 100 => Some(n),
            _ => bail!("numéro de patch invalide : {n}"),
        },
        None => None,
    };
    if args.len() > 2 {
        bail!(USAGE);
    }
    let never = AtomicBool::new(false);
    let mut print = |event| {
        if let ops::Event::Status(line) = event {
            println!("{line}");
        }
    };
    let done = match command.as_str() {
        "export" => {
            let slots: Vec<u8> = slot.map_or_else(|| (0..100).collect(), |n| vec![n]);
            ops::export(&dir, &slots, &never, &mut print)?
        }
        "import" => {
            let slots: Vec<u8> = slot.map_or_else(
                || {
                    (0..100)
                        .filter(|&n| ops::file_path(&dir, n).exists())
                        .collect()
                },
                |n| vec![n],
            );
            ops::import(&dir, &slots, &never, &mut print)?
        }
        _ => bail!(USAGE),
    };
    println!("{done}");
    Ok(())
}
