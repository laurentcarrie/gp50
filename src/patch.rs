//! Conversion entre le contenu binaire d'un patch et le fichier YAML.
//! Le champ `brut` garde les octets d'origine ; les champs lisibles sont
//! réappliqués par-dessus à l'import, donc un aller-retour est sans perte.

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;

use crate::catalog;
use crate::protocol::{BODY_LEN, NAME_LEN, NAME_MAX_CHARS, SLOTS};

/// Noms des modules, dans l'ordre de stockage de la pédale.
pub const MODULES: [&str; 10] = [
    "NR", "PRE", "DST", "AMP", "CAB", "EQ", "MOD", "DLY", "RVB", "NS",
];

/// Couleur des voyants des boutons A et B (relevé sur la pédale).
const BUTTONS_AT: usize = 509;
const COLORS: [(u8, &str); 2] = [(0x05, "vert"), (0x06, "rouge")];

fn color_name(byte: u8) -> Option<String> {
    COLORS.iter().find(|c| c.0 == byte).map(|c| c.1.to_string())
}

const TAG_MODULES_ON: [u8; 4] = [0x01, 0x30, 0x04, 0x00];
const TAG_ORDER: [u8; 4] = [0x02, 0x30, 0x0A, 0x00];
const TAG_EFFECTS: [u8; 4] = [0x03, 0x30, 0x28, 0x00];
const TAG_PARAMS: [u8; 4] = [0x04, 0x30, 0x40, 0x01];
const TAG_VOLUME: [u8; 4] = [0x01, 0x20, 0x01, 0x00];
const TAG_BPM: [u8; 4] = [0x02, 0x20, 0x04, 0x00];
const TAG_FOOTSWITCH: [u8; 4] = [0x03, 0x00, 0x0A, 0x00];

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    pub numero: u8,
    pub nom: String,
    pub volume: u8,
    pub bpm: u32,
    /// "vert" ou "rouge" ; absent, `brut` est conservé.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bouton_a: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bouton_b: Option<String>,
    /// Dans l'ordre de la chaîne.
    pub modules: Vec<Module>,
    pub brut: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Module {
    pub module: String,
    /// "on" ou "off"
    pub etat: String,
    /// off, 1 ou 2
    pub fs: Value,
    pub effet: String,
    #[serde(default)]
    pub reglages: serde_yaml_ng::Mapping,
}

fn offset(body: &[u8], tag: [u8; 4], len: usize) -> Result<usize> {
    let found = body.windows(4).position(|w| w == tag);
    let start = found.with_context(|| format!("section {tag:02x?} absente du patch"))? + 4;
    ensure!(start + len <= body.len(), "section {tag:02x?} tronquée");
    Ok(start)
}

fn u32_at(body: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(body[at..at + 4].try_into().expect("4 octets"))
}

fn put_u32(body: &mut [u8], at: usize, v: u32) {
    body[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// f32 -> nombre YAML sans décimales parasites (1.4 et non 1.399999976).
fn number(v: f32) -> Value {
    if v.fract() == 0.0 && v.abs() < 1e7 {
        Value::from(v as i64)
    } else {
        Value::from(v.to_string().parse::<f64>().expect("f32 formaté"))
    }
}

/// Latin-1, comme sur la pédale.
pub fn name_to_string(name: &[u8; NAME_LEN]) -> String {
    name.iter()
        .take_while(|&&b| b != 0)
        .map(|&b| b as char)
        .collect()
}

impl Patch {
    pub fn decode(numero: u8, name: &[u8; NAME_LEN], body: &[u8; BODY_LEN]) -> Result<Self> {
        let on = u32_at(body, offset(body, TAG_MODULES_ON, 4)?);
        let order = &body[offset(body, TAG_ORDER, 10)?..][..10];
        let effects = offset(body, TAG_EFFECTS, 40)?;
        let params = offset(body, TAG_PARAMS, 320)?;
        let fs = offset(body, TAG_FOOTSWITCH, 8)?;
        let (fs1, fs2) = (u32_at(body, fs), u32_at(body, fs + 4));

        let mut modules = Vec::with_capacity(10);
        for &m in order {
            let m = m as usize;
            ensure!(m < 10, "ordre de chaîne invalide");
            let id = u32_at(body, effects + 4 * m);
            let mut reglages = serde_yaml_ng::Mapping::new();
            for p in catalog::get(m, id)
                .map(|e| &e.params[..])
                .unwrap_or_default()
            {
                let v = f32::from_bits(u32_at(body, params + 4 * (8 * m + p.slot)));
                reglages.insert(p.name.as_str().into(), number(v));
            }
            modules.push(Module {
                module: MODULES[m].into(),
                etat: if on >> m & 1 == 1 { "on" } else { "off" }.into(),
                fs: if fs1 >> m & 1 == 1 {
                    1.into()
                } else if fs2 >> m & 1 == 1 {
                    2.into()
                } else {
                    "off".into()
                },
                effet: catalog::label(m, id),
                reglages,
            });
        }
        Ok(Self {
            numero,
            nom: name_to_string(name),
            volume: body[offset(body, TAG_VOLUME, 1)?],
            bpm: u32_at(body, offset(body, TAG_BPM, 4)?),
            bouton_a: color_name(body[BUTTONS_AT]),
            bouton_b: color_name(body[BUTTONS_AT + 1]),
            modules,
            brut: body.iter().map(|b| format!("{b:02x}")).collect(),
        })
    }

    pub fn encode(&self) -> Result<([u8; NAME_LEN], [u8; BODY_LEN])> {
        ensure!(self.numero < SLOTS, "numero doit être entre 0 et 99");
        ensure!(self.volume <= 100, "volume doit être entre 0 et 100");

        let mut name = [0; NAME_LEN];
        ensure!(
            self.nom.chars().count() <= NAME_MAX_CHARS,
            "nom de plus de {NAME_MAX_CHARS} caractères"
        );
        for (dst, c) in name.iter_mut().zip(self.nom.chars()) {
            *dst =
                u8::try_from(c).map_err(|_| anyhow!("caractère « {c} » non géré dans le nom"))?;
        }

        ensure!(
            self.brut.len() == 2 * BODY_LEN && self.brut.is_ascii(),
            "champ brut invalide"
        );
        let mut body = [0; BODY_LEN];
        for (i, dst) in body.iter_mut().enumerate() {
            *dst = u8::from_str_radix(&self.brut[2 * i..2 * i + 2], 16)
                .context("champ brut invalide")?;
        }

        let on_at = offset(&body, TAG_MODULES_ON, 4)?;
        let order_at = offset(&body, TAG_ORDER, 10)?;
        let effects = offset(&body, TAG_EFFECTS, 40)?;
        let params = offset(&body, TAG_PARAMS, 320)?;
        let fs_at = offset(&body, TAG_FOOTSWITCH, 8)?;
        let volume_at = offset(&body, TAG_VOLUME, 1)?;
        let bpm_at = offset(&body, TAG_BPM, 4)?;

        ensure!(self.modules.len() == 10, "il faut exactement 10 modules");
        let (mut on, mut fs1, mut fs2, mut seen) = (0u32, 0u32, 0u32, 0u32);
        for (position, module) in self.modules.iter().enumerate() {
            let label = &module.module;
            let m = MODULES
                .iter()
                .position(|n| n == label)
                .with_context(|| format!("module inconnu : {label}"))?;
            ensure!(seen >> m & 1 == 0, "module {label} en double");
            seen |= 1 << m;
            body[order_at + position] = m as u8;
            match module.etat.as_str() {
                "on" => on |= 1 << m,
                "off" => {}
                other => bail!("{label} : etat « {other} » (on ou off attendu)"),
            }
            match (module.fs.as_u64(), module.fs.as_str()) {
                (Some(1), _) => fs1 |= 1 << m,
                (Some(2), _) => fs2 |= 1 << m,
                (_, Some("off")) => {}
                _ => bail!("{label} : fs doit valoir off, 1 ou 2"),
            }

            let id = catalog::find(m, &module.effet)
                .with_context(|| format!("{label} : effet inconnu « {} »", module.effet))?;
            let changed = id != u32_at(&body, effects + 4 * m);
            put_u32(&mut body, effects + 4 * m, id);
            let known = catalog::get(m, id)
                .map(|e| &e.params[..])
                .unwrap_or_default();
            if changed {
                // Nouvel effet : repartir de ses valeurs par défaut.
                for p in known {
                    put_u32(
                        &mut body,
                        params + 4 * (8 * m + p.slot),
                        p.default.to_bits(),
                    );
                }
            }
            for (key, value) in &module.reglages {
                let key = key.as_str().context("nom de réglage invalide")?;
                let p = known.iter().find(|p| p.name == key).with_context(|| {
                    format!("{label} : réglage inconnu « {key} » pour {}", module.effet)
                })?;
                let v = value
                    .as_f64()
                    .with_context(|| format!("{label}.{key} : nombre attendu"))?
                    as f32;
                ensure!(v.is_finite(), "{label}.{key} : valeur invalide");
                put_u32(&mut body, params + 4 * (8 * m + p.slot), v.to_bits());
            }
        }

        for (i, color) in [&self.bouton_a, &self.bouton_b].into_iter().enumerate() {
            if let Some(color) = color {
                let (byte, _) = COLORS
                    .iter()
                    .find(|c| c.1 == color)
                    .with_context(|| format!("bouton : « {color} » (vert ou rouge attendu)"))?;
                body[BUTTONS_AT + i] = *byte;
            }
        }
        put_u32(&mut body, on_at, on);
        put_u32(&mut body, fs_at, fs1);
        put_u32(&mut body, fs_at + 4, fs2);
        put_u32(&mut body, bpm_at, self.bpm);
        body[volume_at] = self.volume;
        Ok((name, body))
    }
}
