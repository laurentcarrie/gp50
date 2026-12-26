//! Noms des effets et de leurs réglages (assets/fxid_ring.json).

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::Deserialize;

#[derive(Deserialize)]
pub struct Effect {
    pub name: String,
    /// Matériel simulé.
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub params: Vec<Param>,
}

#[derive(Deserialize)]
pub struct Param {
    pub name: String,
    #[serde(rename = "algId")]
    pub slot: usize,
    #[serde(default)]
    pub default: f32,
    #[serde(default)]
    pub min: f32,
    #[serde(default)]
    pub max: f32,
    #[serde(default)]
    pub step: f32,
    #[serde(default)]
    pub unit: String,
}

#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "moduleId")]
    module: usize,
    #[serde(flatten)]
    effect: Effect,
}

fn all() -> &'static HashMap<(usize, u32), Effect> {
    static CATALOG: OnceLock<HashMap<(usize, u32), Effect>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let raw: HashMap<String, Entry> =
            serde_json::from_str(include_str!("../assets/fxid_ring.json"))
                .expect("catalogue embarqué invalide");
        raw.into_iter()
            .filter_map(|(id, e)| Some(((e.module, id.parse().ok()?), e.effect)))
            .collect()
    })
}

pub fn get(module: usize, id: u32) -> Option<&'static Effect> {
    all().get(&(module, id))
}

/// Nom lisible, ou identifiant hexadécimal si le nom manque ou est ambigu.
pub fn label(module: usize, id: u32) -> String {
    match get(module, id) {
        Some(e) if find(module, &e.name) == Some(id) => e.name.clone(),
        _ => format!("0x{id:08X}"),
    }
}

pub fn find(module: usize, name: &str) -> Option<u32> {
    if let Some(hex) = name.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16).ok();
    }
    let mut ids = all()
        .iter()
        .filter(|((m, _), e)| *m == module && e.name == name)
        .map(|((_, id), _)| *id);
    let id = ids.next()?;
    ids.next().is_none().then_some(id)
}

/// Identifiants des effets disponibles pour un module, triés.
pub fn ids(module: usize) -> Vec<u32> {
    let mut ids: Vec<u32> = all()
        .keys()
        .filter(|(m, _)| *m == module)
        .map(|&(_, id)| id)
        .collect();
    ids.sort_unstable();
    ids
}
