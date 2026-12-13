# ProcDoze

ProcDoze remembers which CPUs and priority you want each program to use. Set them once and the same rules apply the next time the program starts.

You can also mute a game when you switch to another window and bring the sound back when you return.

## Requirements

| | Supported |
| --- | --- |
| Operating system | Windows 11 x64 |
| CPU | Up to 64 logical processors in one processor group |
| Interface | Korean and English |

## Installation

[Download ProcDoze 1.1.1](https://github.com/savepenguins/ProcDoze/releases/download/v1.1.1/ProcDoze-1.1.1-win-x64.exe) and run the installer. Click the ProcDoze icon in the notification area to open the process list. Press `Ctrl+F` to search by executable name or PID.

On a clean installation, the rule list is empty and both AutoDoze and audio control are off. Installing ProcDoze and saving CPU rules require administrator approval.

ProcDoze pauses CPU control while Process Lasso’s `ProcessGovernor.exe` is running.

## Choose CPUs for a program

1. Right-click the process and choose **Affinity · Always**.
2. Select the CPU numbers you want and click **Apply**.

**Affinity** limits the program to the CPUs you selected. Choose **CPU Sets** if you prefer those CPUs but want Windows to be able to use others as well.

You can set priority from the same menu. **Now** changes only the running process. **Always** saves the setting for future launches.

The **Rules** tab shows what you saved. Right-click a process and choose **Properties & history** to see its current settings.

## Mute a game while you use another window

1. Right-click the game in the process list and choose **Audio → Mute in background**.
2. Right-click the tray icon and enable **Audio control**.

Switch out of the game with `Alt+Tab` to mute it. Switch back to restore the sound. If you muted the game yourself, it stays muted.

To set a volume for each game, open **Audio** and drag its slider. You can hear the game while you adjust the volume.

## AutoDoze

AutoDoze temporarily lowers the priority of a background process that keeps using a lot of CPU. When you switch back to that program, AutoDoze restores its priority.

By default, total CPU usage must reach 75% and the process must use at least 15% of the CPU for two seconds. Click **AutoDoze** in the upper right to adjust these thresholds. To leave a program alone, right-click it and choose **Exclude from AutoDoze**.

## Exiting and uninstalling

Closing the window leaves ProcDoze in the notification area. **Exit tray** releases automatic mutes and stops AutoDoze. The Windows service continues to apply saved CPU rules.

To uninstall, open **Settings → Apps → Installed apps** in Windows and remove ProcDoze. Saved settings are kept for the next installation.

## Backups

- Use **Export** in settings to save your CPU rules. **Import** replaces the current rules and saves a copy of the previous ones in `%LOCALAPPDATA%\ProcDoze\before-import.json`.
- Audio settings are stored separately. Exit the tray app before copying `%LOCALAPPDATA%\ProcDoze\audio.json`.

## Links

- [한국어](README.md)
- [Build instructions](BUILD.md)
- [Release notes](https://github.com/savepenguins/ProcDoze/releases)
