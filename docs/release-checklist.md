# Release Checklist

How to cut a release of this project.

## How a release is built

Pushing a git tag of the form `vX.Y.Z` triggers `.github/workflows/release.yml`, which builds
native **Windows**, **macOS** and **Raspberry Pi** binaries and assembles them into a **draft**
GitHub release. The release is created as a draft — it is not public until someone publishes it.

There is **one download per platform**, each carrying the PDF guides under `Documents/`:

| Download | What it is |
|---|---|
| `refbox-windows.zip` | `refbox.exe` plus `Documents/` |
| `refbox-macos.dmg` | a disk image holding a **universal** `refbox.app` — one app that runs natively on both Intel and Apple-silicon Macs — plus an `Applications` shortcut and `Documents/` |
| `refbox-raspberry-pi.zip` | the `refbox` binary and its `.sha256`, plus `Documents/` |

Alongside them sit the loose `refbox-aarch64-linux` and `refbox-aarch64-linux.sha256`, which
in-app self-update fetches by exact name.

> The single combined `refbox.zip` was **retired on 2026-09-11**. If you are looking for it, it
> is gone on purpose — take the download for your platform instead.

The same workflow also builds the **overlay** for the Raspberry Pi and attaches it as three
separate assets — `overlay.zip`, `overlay-aarch64-linux` and its `.sha256`. They are deliberately
*not* inside any of the refbox downloads. The overlay has no self-update, so a person copies the
binary to the streaming machine by hand.

It also attaches **`streaming-tools-windows.zip`**: the Windows programs for each court's streaming
mini PC (`overlay.exe` with NDI® output, `overlay-bridge.exe`, `stream-manager.exe`), plus
`streaming-setup.md` and a `README.txt`. It's built by `.github/workflows/streaming-tools.yml`, the
same workflow that builds it for pull requests. See `docs/streaming-setup.md`.

## Version bump (do this first, on its own commit/PR)

Bump **every** crate version in lockstep — and this **includes `wireless-remote`**, which is a
*separate* Cargo workspace and therefore easy to forget. Always bump it too.

Crates to bump (own `version`, plus any internal path-dependency `version = "X.Y.Z"` references):

- `fonts`
- `matrix-drawing`
- `uwh-common`
- `wireless-modes`
- `overlay`
- `overlay-bridge`
- `led-panel-sim`
- `schedule-processor`
- `refbox`
- `stream-manager`
- **`wireless-remote`** ← separate workspace; do not skip it

> Check this list against reality before trusting it — it has drifted once already, when
> `overlay-bridge` was added to the workspace and not to this list. The crates that need
> bumping are every `members` entry in the root `Cargo.toml` except `alphagen` (which stays
> at `0.1.0`), plus `wireless-remote`. Never touch anything under `vendor/` — those version
> numbers belong to third-party code.

Steps:

1. In each crate's `Cargo.toml`, change `version = "<old>"` to `version = "<new>"` (this also
   updates the internal path-dependency references, which use the same `version = "<old>"`
   string).
2. Run `cargo check --workspace` from the repo root to regenerate the main `Cargo.lock`. This
   does **not** touch `wireless-remote` (separate workspace) — leave `wireless-remote/Cargo.lock`
   as-is, matching previous releases. Do **not** run cargo inside `wireless-remote/` (different
   toolchain — see `.claude/rules/embedded.md`).
3. Commit as `chore(workspace): bump version to <new>` and merge to `master` via the merge queue.

> The wireless-remote bump is a version number only — no firmware code change, and the physical
> remotes do **not** need re-flashing for a refbox release.

## Cut the release

1. With the bump merged on `master`, push the tag: `git tag vX.Y.Z <master-sha> && git push origin vX.Y.Z`.
2. Wait for `release.yml` to finish; a **draft** release appears under Releases.
3. Download every asset from the draft and **verify the packaging** — see below, all sections.
   Do not skip this: "test the platform builds" used to be all this step said, and a macOS app
   that could not launch shipped in five consecutive releases before anyone noticed.
4. When satisfied, **publish** the draft. (Keep `--draft=true` on any `gh release edit`, or it
   publishes early.)

## Verify the draft before publishing

Passing artifacts between jobs **strips the executable bit** — GitHub stores each artifact as a
zip and does not preserve file permissions, so everything arrives as `644`. A `chmod` step in
`release.yml` restores it for the Pi binary before zipping. The macOS app no longer needs that
treatment: it is assembled into the disk image on the macOS runner and never travels as loose
files. **No PR-time CI covers packaging at all**, because `release.yml` runs only on a `v*.*.*`
tag. So the draft is the first and last chance to catch a bad build.

Check the archives themselves, not just that they download:

```bash
unzip -Z refbox-windows.zip | grep -E 'refbox\.exe$|Documents/.*\.pdf$'
unzip -Z refbox-raspberry-pi.zip | grep -E 'refbox$|Documents/.*\.pdf$'
```

- [ ] `refbox-windows.zip` lists `refbox.exe` **and three PDFs** under `Documents/`. An empty
      result is a FAILURE, not a pass.
- [ ] `refbox-raspberry-pi.zip` lists `refbox` **and three PDFs** under `Documents/`.
- [ ] The `refbox` line starts with `-rwxr-xr-x`. If it reads `-rw-r--r--`, the build is broken —
      **do not publish.**
- [ ] `refbox.exe` is a file, not a folder containing another `refbox.exe`.
- [ ] The release carries `refbox-aarch64-linux` and `refbox-aarch64-linux.sha256` as **loose
      assets**. In-app self-update looks these up by exact name (`BIN_ASSET` / `SUM_ASSET` in
      `refbox/src/updater/release.rs`) and fails if either is missing or renamed. A copy of the
      binary and its checksum also appears inside `refbox-raspberry-pi.zip` — that is normal.
- [ ] `refbox.zip` is **absent**. It was retired on 2026-09-11; if it reappears, something has
      been reverted.
- [ ] **On the Pi**, open Settings → App → CHECK VERSION and confirm the yellow **Check for
      Updates** button is present on that page. It is deliberately absent on Windows and macOS,
      where the update asset is the wrong binary — but nothing in CI runs on a Pi, so this is
      the only place that half of the gate is ever checked. If it is missing here, self-update
      is broken for the machines that actually use it.

### The macOS disk image

Mount `refbox-macos.dmg` and check:

- [ ] It contains `refbox.app`, an `Applications` shortcut, and a `Documents` folder holding the
      same PDF guides as the Windows download.
- [ ] `refbox.app` launches on an **Intel** Mac.
- [ ] `refbox.app` launches on an **Apple-silicon** Mac. One machine cannot prove a universal
      build — both are required.
- [ ] On the Apple-silicon Mac, with refbox running, open **Activity Monitor**, find `refbox`,
      and read the **Kind** column. It must say **Apple**. If it says **Intel**, the universal
      build silently failed and the Mac is running it through translation — **do not publish.**
- [ ] The app shows its icon rather than a blank page.

On first start macOS says *"refbox" is damaged and can't be opened*, because the app is ad-hoc
signed rather than notarised (an older macOS may instead say the developer cannot be verified).
Apple code signing was **dropped on 2026-09-11**, so this is permanent and expected; the file is
not damaged. First drag `refbox.app` onto the `Applications` shortcut (the mounted image is
read-only), then clear the message in Terminal with
`xattr -dr com.apple.quarantine /Applications/refbox.app`. That works whatever the wording. What
you are checking for is the *different* error — *"The application 'refbox' can't be opened."*,
with no mention of damage or the developer — which means a missing executable bit. The disk
image exists partly to make that one impossible.

**Sending the build to testers:** a draft release is visible only to people with write access to
this repository, and its asset links require authentication — so the link cannot be shared.
Download `refbox-macos.dmg` and send the **file**. Passing it through Windows or a cloud drive is
the exact path that used to corrupt the old zip, so doing so is itself a test.

### The overlay assets

The overlay ships on this same release as separate assets. It has no self-update, so someone copies
the binary to the streaming machine by hand.

```bash
unzip -Z overlay.zip | grep -E 'Raspberry Pi/overlay$'
```

- [ ] **Exactly one line** comes back. An empty result is a FAILURE, not a pass.
- [ ] It starts with `-rwxr-xr-x`. If it reads `-rw-r--r--`, do not publish.
- [ ] `file` on the extracted binary reports `ELF 64-bit LSB ... ARM aarch64`.
- [ ] Its SHA-256 matches `overlay-aarch64-linux.sha256`.
- [ ] `overlay-aarch64-linux` and `overlay-aarch64-linux.sha256` are present as loose assets.
      **These always download non-executable** — GitHub serves release assets with no Unix mode, so
      whoever installs one runs `chmod +x`. Expected, not a defect. `overlay.zip` is the copy that
      arrives runnable.
- [ ] **None** of the refbox downloads contain overlay files. The overlay is deliberately separate.

### The streaming tools

```bash
unzip -Z streaming-tools-windows.zip
```

- [ ] It lists **`overlay.exe`, `overlay-bridge.exe`, `stream-manager.exe`, `streaming-setup.md`
      and `README.txt`**, and nothing else.
- [ ] `README.txt` contains the NDI® trademark notice and the https://ndi.video link (required by the
      NDI SDK licence).
- [ ] On a Windows PC with NDI Tools installed, `overlay.exe` starts and appears as an NDI source in
      vMix.
- [ ] **None** of the refbox downloads contain these files.
