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
| ↑ ↓ PgUp PgDn | select a patch, on the pedal too (unsaved changes on the pedal are lost) |
| Enter | open the patch editor |
| `e` / `E` | export the patch / all 100 |
| `i` / `I` | import the patch / every file present |
| `a` | assign a named patch to the selected slot (writes `NN.yml`, then `i` sends it) |
| `v` / `w` | compare the selected file / every file with the pedal |
| `r` | reload from the pedal |
| Esc | stop after the current patch |
| `q` | quit |

`v` reads the selected patch and `w` every patch that has a file (about a minute for 100), then colors the list: **green** if the
pedal matches the file, **yellow** if it differs or the file is invalid. No color means not compared, or
the file changed since. Exported and imported patches turn green. Unsaved changes on the pedal are
lost, and a patch edited on the pedal afterwards is only detected by checking it again.

If the patch directory is tracked by git, checking also marks the files: `M` modified since the last commit,
`?` not committed yet. Git-ignored directories get no mark. The import backups in
`patches/sauvegardes/` are ignored.

Press `o` or `y` to confirm when asked, any other key to cancel.

## Named patches

```sh
cargo run --release -- named
```

copies every patch of `patches/` whose name is not `GP-50` to `named/<name>.yml`, overwriting existing
files of the same name. When two patches share a name, the lowest number wins and a warning is printed.
Path separators in a name are replaced by `_`.

## Patch editor

The editor opens the local `NN.yml` file if it exists, otherwise it reads the pedal (which switches
patches for a moment, so unsaved changes on the pedal are lost). Edits stay in memory until saved.

| Key | Action |
|---|---|
| ↑ ↓ | select name, volume, BPM or a module |
| ← → | change the volume, the BPM or the effect of the module (PgUp/PgDn: by 10) |
| Space | module on/off |
| `f` | footswitch: off, 1, 2 (3 modules per footswitch at most) |
| Enter | edit the name, or open the parameters of the module |
| `s` | save to `NN.yml` |
| `i` | save, then import to the pedal |
| `p` | reload from the pedal |
| Esc | back to the list; the patch is then compared with the pedal and colored |

Changing an effect resets its parameters to their default values. The chain order cannot be changed
here; edit the order of `modules` in the file.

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
write is checked by reading the patch back, and tried again up to 3 times if it differs.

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
