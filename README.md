# gp50

Export and import the patches of a Valeton GP-50 (USB) as YAML files, one file per patch.

```sh
cargo run --release                  # interactive interface
cargo run --release -- export        # all 100 patches into patches/
cargo run --release -- export 39     # a single patch
cargo run --release -- import 39     # patches/39.yml to the pedal
cargo run --release -- import        # every file present in patches/
cargo run --release -- -d sounds export   # use another directory
```

System dependency (Linux): `libasound2-dev`.

The program's messages and the YAML keys are in French.

## Interface

| Key | Action |
|---|---|
| ↑ ↓ PgUp PgDn | select a patch |
| Enter | show the modules of the patch, with on/off and footswitch |
| `e` / `E` | export the patch / all 100 |
| `i` / `I` | import the patch / every file present |
| `r` | reload from the pedal |
| Esc | stop after the current patch |
| `q` | quit |

The module screen reads the local `NN.yml` file if it exists, otherwise the pedal. Press `p` there to
read the pedal, and Esc to go back. Reading the pedal switches patches for a moment, so unsaved
changes on the pedal are lost.

Press `o` or `y` to confirm when asked, any other key to cancel.

## `NN.yml` files

`NN` is the patch number on two digits (`00` to `99`).

| Key | Meaning |
|---|---|
| `numero` | patch number, must match the file name |
| `nom` | patch name, 16 characters at most |
| `volume` | patch volume, 0 to 100 |
| `bpm` | tempo |
| `modules` | the 10 modules, in signal chain order |
| `brut` | the original patch data, do not edit |

Each module has:

| Key | Meaning |
|---|---|
| `module` | `NR`, `PRE`, `DST`, `AMP`, `CAB`, `EQ`, `MOD`, `DLY`, `RVB` or `NS` (N→S) |
| `etat` | `on` or `off` |
| `fs` | footswitch: `off`, `1` (A) or `2` (B) |
| `effet` | effect name, or a hexadecimal identifier if it is not in the catalog |
| `reglages` | effect parameters |

- When you change `effet`, remove the old `reglages` or replace them with those of the new effect.
  Parameters you leave out take their default value.
- The readable fields are applied on top of `brut`, so an unchanged file is written back byte for byte.
- To copy a patch to another slot, change both the file name and `numero`.

## Import

Importing overwrites patches on the pedal. All files are validated before the first write.
The current version of each patch is first saved in `patches/sauvegardes/<timestamp>/`, and each
write is checked by reading the patch back.

To restore a saved patch:

```sh
cargo run --release -- -d patches/sauvegardes/<timestamp> import
```

## Releasing

```sh
scripts/bump.sh patch      # or minor, major
git push --follow-tags
```

The script bumps the version in `Cargo.toml` and `Cargo.lock`, runs the tests, commits and creates the
`vX.Y.Z` tag. `gp50 --version` prints the current version.

## Credits

The SysEx protocol and the effect catalog (`assets/fxid_ring.json`) come from
[drewmerc302/valeton-gp50](https://github.com/drewmerc302/valeton-gp50), MIT license
(`assets/LICENSE-valeton-gp50`).

This is an unofficial project, not affiliated with Valeton.

## License

MIT, see `LICENSE`.
