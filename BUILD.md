# ProcDoze 1.1.1 build

Use native Windows 11 x64, Rust stable MSVC x64 with Cargo, MSVC build tools, Windows SDK and Inno Setup 6.7.3. The release script uses one build job. The installer takes its binary from the project directory and places the resulting installer in the parent directory.

```powershell
cargo fmt --check
cargo clippy --release --all-targets --locked -- -D warnings
cargo test --release --locked -- --test-threads=1 audio_profiles clean_defaults_and_legacy live_windows_round_trip link_round_trip log_survives_closing
.\release.ps1 -Compiler 'C:\Program Files (x86)\Inno Setup 6\ISCC.exe'
```

The source bundle includes no user data. The default rules are compiled into the binary. Use the installer to register the service and tray. Launching the raw binary from a build directory is intended for UI development only. It uses a sibling settings.json and cannot connect to the system service.

For a signed release, pass -RequireSignature, -SigningThumbprint and -TimestampUrl to release.ps1. Use a trusted certificate in CurrentUser\My with its code signing key available via the provider. Choose the RFC 3161 URL specified by the provider. The script locates the x64 Windows SDK SignTool or accepts -SignTool. It signs the executable, uninstaller and installer, then checks the executable and installer for a valid signature, matching publisher certificate and timestamp. A missing certificate stops the signed build. Without signing parameters the result is unsigned. Verify the installed uninstaller separately and regenerate SHA256SUMS after signing. Keep credentials and private keys out of the source tree.

## Audio

Audio preferences are optional per-user data. Do not include audio.json in a release. No audio worker starts without an enabled, nonempty list. The tray uses a Core Audio MTA worker, session callbacks and a foreground win-event hook. The recovery child reads session identities over an anonymous pipe. The Windows service never handles audio. Check new sessions, manual mute ownership, switching focus, preview, removal and tray shutdown with a silent test session.

## Support and release checks

- Supported targets have one processor group, 1–64 logical CPUs and Windows 11 x64. Test on representative SMT, hybrid and high-DPI configurations before wide release. The live round-trip test uses a short-lived child process. It skips the multi-CPU portion if only one logical CPU is available.
- Check both a clean Windows installation without Lasso and an upgrade with saved settings. Exercise cancellation, rollback, standard user permissions, restart, logon, tray recovery and uninstall on a disposable system. The installer leaves saved configuration intact. The legacy scheduled task is retired only after successful startup.
- For an extended soak, compare process private bytes, CPU time, handle count and write bytes with the window closed, during repeated open/close and after resume from sleep. Persistent event logging is opt-in.
- The CPU and priority controls use the Windows APIs. The EcoQoS policy controls execution speed through SetProcessInformation. I/O priority uses the native ProcessIoPriority class. A denial or unsupported result is surfaced to the user.

[Windows power throttling](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-setprocessinformation) · [Process information classes](https://ntdoc.m417z.com/processinfoclass) · [Inno Setup](https://jrsoftware.org/isinfo.php)
