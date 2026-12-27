Install Windence from [Microsoft Store](https://apps.microsoft.com/detail/9PJ0NRJRJWH8).
Microsoft signs the app and delivers updates through Store. You can also use
our own installer below, without Store.

### Downloads

- **Windence-Store-Installer.exe** is Microsoft's small installer. It downloads
  the latest certified Windence version from Store. Its Microsoft signature is
  verified in Windows CI.
- **Windence-…-windows-x64-setup.exe** is our own installer. It has this exact
  version, needs no administrator rights and does not use Store. It does not
  update itself: run a newer one over it. It is not signed, so Windows may
  warn about an unknown publisher.
- The versioned **.msix** is an unsigned upload package for Partner Center.
  Use one of the installers above for normal installation.
- The `.sha256` files contain checksums for the corresponding downloads.

Store availability can lag behind this source release while certification completes.

### Requirements

Windows 10 version 2004 (build 19041) or newer, or Windows 11, on an x64 PC.
Spotify Premium and a Spotify developer Client ID are required. Playing through
Soloist also takes your own API key for it. Windence guides you through all of
this on first launch.

Both versions share one profile, so you can switch between them. Quit Windence
with Ctrl+Q first, and keep only one of them installed.
The app uses the existing `%APPDATA%\Cadence` profile and Credential Manager
entries. The [migration checklist](https://github.com/ForeverInLaw/windence/blob/windows-port/docs/windows-validation.md#store-package)
explains how to verify the transition before removing the older installation.
