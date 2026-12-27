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
| `e` / `E` | 🎸→💻 copy the patch / all 100 from the pedal to the laptop |
| `i` / `I` | 💻→🎸 send the patch (no confirmation) / every file present (asks first) to the pedal |
| `a` | assign a named patch to the selected slot |
| `n` | save the selected `NN.yml` to `named/<name>.yml` (asks before replacing a different patch) |
| `v` / `w` | check the selected patch / every patch |
| `r` | reload from the pedal |
| `t` | open or close the tuner of the pedal (also in the patch editor) |
| `d` | start or stop the drum machine of the pedal (also in the patch editor) |
| `m` / `M` | next / previous drum pattern (the pedal has 10) |
| `+` / `-` | drum volume up / down by 5 |
| `1` / `2` | press footswitch A / B on the pedal, without changing patch or saving (also in the patch editor) |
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

The buttons are drawn twice: `Défaut` is how the patch is loaded (what you edit), `Pédale` how they are on
the pedal now. The pedal is read when the patch is opened and after `1`, `2`, `i` or `e`; press `r` to read
it again after using the footswitches.

![Patch editor](docs/editor.svg)

The editor opens the local `NN.yml` file if it exists, otherwise it reads the pedal. Edits stay in memory
until saved.

| Key | Action |
|---|---|
| ↑ ↓ | select name, volume, BPM, the footswitches or a module |
| ← → | change the volume, the BPM or the effect of the module (PgUp/PgDn: by 10) |
| `l` | list the effects available for the module, with the hardware they model |
| Space | module on/off, or color of the selected footswitch (← → choose A or B) |
| `f` | footswitch: off, 1, 2 (3 modules per footswitch at most) |
| Enter | edit the name (10 characters at most), or open the parameters of the module |
| `s` | save to `NN.yml` |
| `e` | 🎸→💻 copy the patch from the pedal to `NN.yml` (asks first; unsaved edits are lost) |
| `i` | 💻→🎸 save, then send to the pedal |
| `p` | reload from the pedal |
| Esc | back to the list, where the patch is checked again |

The bottom of the frame shows what the footswitches A (`fs: 1`) and B (`fs: 2`) control, and the state
loaded with the patch, as in `A : RVB off   B : —`.

In the `A` and `B` columns, a letter means the module is on in one position of that footswitch, and its
color, green or red, says which one. So a module is active at load when the color of its letter is the one of
the button drawn above. A module with no footswitch that is always on shows a blue `ON` in both columns.

Modules have the colors of the pedal screen when they are on or assigned to a footswitch, and are greyed
otherwise (a true color terminal is needed).
Changing an effect resets its parameters to their default values. The chain order cannot be changed here;
reorder `modules` in the file.

### Parameters

![Parameters of a module](docs/params.svg)

Each parameter is shown as it is in memory (what you edit), in the file, on the pedal, in the last git
commit and in the named patch. A value that differs from the one in memory is yellow; if the effect is not
the same there, its name is shown instead. `—` means there is no such patch.

### Differences with the named patch

When `named/<patch name>.yml` exists:

- a module whose effect, on/off or footswitch differs shows the named value in parentheses, as in
  `COMP (COMP4)` or `on (off)`;
- a `*` after the module name means its effect or one of its parameters differs;
- the parameter screen has a column for it, see above.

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
| `bouton_a`, `bouton_b` | light of the footswitches A and B: `vert` (off) or `rouge` (on); may be omitted |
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
