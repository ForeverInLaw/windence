# Releasing

A release comes from a version tag and from nothing else. No commit, branch or
pull request publishes anything.

## Cut one

1. Set the new version in `Cargo.toml` and commit it.
2. Tag and push:

   ```powershell
   git tag -a v0.5.0 -m "Windence 0.5.0"
   git push origin v0.5.0
   ```

That is the whole job. The Release workflow does the rest.

Give the tag a suffix, such as `v0.5.0-rc1`, and the workflow only builds
artifacts. Nothing goes to Store or to the GitHub releases page.

## What the workflow does

It runs on `windows-2025`, whose image already carries the Rust version
`rust-toolchain.toml` asks for, Inno Setup, and the Visual Studio
redistributable the app ships beside itself. The job installs none of them. It
does cache the compiled dependencies between releases, which matters more than
it sounds: gpui, librespot and SQLite all build from source, and on a
cold run that is nearly the whole job.

1. Builds the binary once and packages it as our own installer, a zip and the
   MSIX for Microsoft Store. The scripts stop if the tag and the version in
   `Cargo.toml` disagree.
2. Installs and opens the MSIX and our installer on the clean runner, then
   removes them.
3. Attests the MSIX and our installer with GitHub, so anyone can check a
   download came from this repository:

   ```powershell
   gh attestation verify Windence-1.5.0-windows-x64-setup.exe --repo ForeverInLaw/windence
   ```

4. Downloads Microsoft's Store installer and checks its signature.
5. Submits the MSIX to Microsoft Store. See the
   [delivery guide](docs/microsoft-store.md).
6. Publishes the GitHub release with our installer, Microsoft's installer, the
   MSIX and their `.sha256` files. The zip stays a workflow artifact.

Step 6 waits for step 5: if the Store submission fails, there is no GitHub
release either. Start the workflow by hand from the Actions tab and it builds
and checks everything, but submits and publishes nothing.

## The release notes

The Conventional Commit type in front of each subject picks the section. The
wording lives in `cliff.toml`.

| Type | Section |
| --- | --- |
| `feat` | New |
| `fix` | Fixed |
| `perf` | Faster |
| `refactor` | Reworked |
| `docs` | Docs |
| `build`, `chore(deps)` | Build and dependencies |
| `chore`, `ci`, `style`, `test` | Groundwork, in a collapsed block |
| `revert` | left out |

Probes, logging and formatting are real work, and dropping them would be a lie
about what went into the release. They are also not what someone downloading an
installer came to read. So they stay, folded into the Groundwork block, with
repeated subjects collapsed to one line.

To read the notes before tagging:

```powershell
git cliff --strip header --unreleased --tag v0.5.0
```

The workflow downloads `git-cliff` itself. Install it locally only for that
preview:

```powershell
cargo install git-cliff
```
