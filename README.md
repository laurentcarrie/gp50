# gp50

A terminal interface to manage the patches of a Valeton GP-50 over USB: export and import them as YAML
files, edit them, compare them with the pedal and keep a library of named patches.

![Patch list](docs/list.svg)

The program's messages and the YAML keys are in French. This is an unofficial project, not affiliated
with Valeton.

## Getting started

Requirements: Rust, and on Linux the `libasound2-dev` package. Connect the pedal with a USB data cable and
switch it on.

```sh
cargo run --release
```

Press `E` to export the 100 patches into `patches/`.

> [!WARNING]
> Moving in the list, reading a patch and checking all change the active patch of the pedal. **Changes made
> on the pedal and not saved there are lost.**

## Patch list

| Key | Action |
|---|---|
| ↑ ↓ PgUp PgDn Home End | select a patch, on the pedal too |
| Enter | open the patch editor |
| `e` / `E` | export the patch / all 100 |
| `i` / `I` | import the patch (no confirmation) / every file present (asks first) |
| `a` | assign a named patch to the selected slot |
| `n` | save the selected `NN.yml` to `named/<name>.yml` (asks before replacing a different patch) |
| `v` / `w` | check the selected patch / every patch |
| `r` | reload from the pedal |
| Esc | stop after the current patch |
| `q` | quit |

Press `o` or `y` to confirm when asked, any other key to cancel.

### Checking

At startup, the list opens on the active patch of the pedal and checks it. The active patch is read as it
is on the pedal, unsaved changes included.

`v` reads the selected patch and `w` every patch that has a file (about a minute for 100).

| What you see | Meaning |
|---|---|
| green line | the pedal matches `patches/NN.yml` |
| yellow line | the pedal differs from the file, or the file is invalid |
| no color | not checked, or the file changed since |
| `M` | file modified since the last git commit |
| `?` in the first mark column | file not committed yet |
| `=` | the pedal patch is identical to `named/<its name>.yml` |
| `≠` (red) | it differs from `named/<its name>.yml` |
| `?` in the second mark column | there is no `named/<its name>.yml` |

Git marks need the patch directory to be tracked by git. A patch called `GP-50` with no named file gets no
mark. A patch changed on the pedal afterwards is only detected by checking it again.

## Patch editor

![Patch editor](docs/editor.svg)

The editor opens the local `NN.yml` file if it exists, otherwise it reads the pedal. Edits stay in memory
until saved.

| Key | Action |
|---|---|
| ↑ ↓ | select name, volume, BPM or a module |
| ← → | change the volume, the BPM or the effect of the module (PgUp/PgDn: by 10) |
| `l` | list the effects available for the module, with the hardware they model |
| Space | module on/off |
| `f` | footswitch: off, 1, 2 (3 modules per footswitch at most) |
| Enter | edit the name (10 characters at most), or open the parameters of the module |
| `s` | save to `NN.yml` |
| `i` | save, then import to the pedal |
| `p` | reload from the pedal |
| Esc | back to the list, where the patch is checked again |

Modules have the colors of the pedal screen and are greyed when off (a true color terminal is needed).
Changing an effect resets its parameters to their default values. The chain order cannot be changed here;
reorder `modules` in the file.

### Parameters

![Parameters of a module](docs/params.svg)

### Differences with the named patch

When `named/<patch name>.yml` exists:

- a module whose effect, on/off or footswitch differs shows the named value in parentheses, as in
  `COMP (COMP4)` or `on (off)`;
- a `*` after the module name means its effect or one of its parameters differs;
- the parameter screen shows the named values in parentheses, or the named effect in the title if it is
  not the same.

## Named patches

`named/` is a library of patches, one file per patch name, that you can put into any slot.

![Assigning a named patch](docs/assign.svg)

`a` in the list replaces `patches/NN.yml` with the chosen patch; `i` then sends it to the pedal.

`n` adds the selected patch to the library. To fill it from all the files of `patches/` at once:

```sh
cargo run --release -- named
```

This copies every patch whose name is not `GP-50`, overwriting files of the same name. When two patches
share a name, the lowest number wins and a warning is printed. Path separators in a name become `_`.

## Command line

```sh
gp50 [-d DIR]                  # interactive interface
gp50 [-d DIR] export [NUMBER]  # one patch, or all 100
gp50 [-d DIR] import [NUMBER]  # one patch, or every file present, without confirmation
gp50 [-d DIR] named            # fill named/
gp50 --version
```

`DIR` is `patches` by default; `named/` sits next to it. With Cargo: `cargo run --release -- export 39`.

## Import safety

All files are validated before the first write. The current version of each patch is first saved in
`patches/sauvegardes/<timestamp>/` (ignored by git), and each write is checked by reading the patch back,
and tried again up to 3 times if it differs.

To restore a saved patch:

```sh
cargo run --release -- -d patches/sauvegardes/<timestamp> import
```

## `NN.yml` files

`NN` is the patch number on two digits (`00` to `99`).

| Key | Meaning |
|---|---|
| `numero` | patch number, must match the file name |
| `nom` | patch name, 10 characters at most |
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
