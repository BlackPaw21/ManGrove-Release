![Mangrove](docs/banner.png)

# Mangrove

A small mod manager for GTA VI story mode on PC. It works with the runner you already use. One Windows program, no installer, about 8 MB, and free.

![My mods, drawn as a box cover](docs/page/my-mods.png)

## What it does

- **Browse about 1,000 mods from five lists in one place:** aVIary, PortWatch, GitHub, GTA6-Mods.io and GTA6-Mods.fr. A mod that is on several sites shows up once.
- **Knows your runner.** Pick the program that runs your game. Mods known not to work on it are hidden, "Works on" shows only those that reviewers or players confirmed, and files go into the folders that runner reads.
- **Handles several runners.** Each one keeps its own mods and undo history. Change between them in Settings.
- **Installs with one click** and shows which files it will add before it copies anything.
- **Keeps mods up to date.** Updates install when Mangrove starts and when you press "Check for updates". You can change that to asking first in Settings, or keep a single mod at its version.
- **Has our own trainer, [Flamingo](https://github.com/BlackPaw21/Flamingo),** in its list, with how to use it. It installs and updates like every other mod.
- **Undoes any change.** Every file that an install, update or removal replaced can be put back.
- **Copies your saves** before each install and update, and keeps the last ten copies.
- **Switches mods on and off** one by one, or all at once to play the plain game.
- **Shows all your mods** on one cover, or as a list you can filter, sort and search.
- **Warns** about missing requirements, known conflicts and two mods on the same key.
- **Starts the game** with one button, through your runner or a launcher that you choose in Settings.
- **Dark or daylight colours.** Every button also works from the keyboard, and Ctrl with + or - changes the size of everything.
- **Updates itself** when you press "Update Mangrove". The button appears when there is a new version.

![Browse](docs/page/browse.png)

## What you need

- Windows 10 or 11, 64-bit.
- Your own copy of the game, and a runner that already starts it. Mangrove does not include, download or update either one. It only manages mods.

## Install

1. Download the zip from [Releases](../../releases/latest).
2. Unzip it into a folder of its own.
3. Start `Mangrove.exe`. It looks for a runner in the usual place. If it finds none, press "Choose your runner" and pick the program that runs the game.

The program is not signed, so Windows may show a warning the first time. Every release is built by GitHub, and its page shows the SHA-256.

**Update:** press "Update Mangrove" in the menu on the left, or look for a new version in Settings. Your mods, settings and undo copies stay.

**Remove:** delete its folder. Your mods stay installed.

## What happens to a download

1. Only HTTPS. The SHA-256 is compared whenever the author's release or aVIary publishes one.
2. Archives that try to write outside their folder are refused.
3. Microsoft Defender scans the archive and its contents. Without a clean result, nothing is installed. You can switch this off in Settings.

A clean scan lowers the risk. It does not prove that a mod is safe, so prefer mods marked "Reviewed", which aVIary's reviewers checked.

Mangrove treats its own updates the same way. It also starts the new version once as a test before it replaces the old one, and refuses a release without a checksum.

VISE is installed by its own installer. Real Car Logos builds its files with an installer that needs you, so Mangrove only tells you about new versions.

## What it does not do

- Mods that unlock what has to be paid for (GTA+, the Ultimate Edition, the Vintage Vice City pack) are not listed and cannot be installed.
- 18+ mods are hidden until you switch them on.
- LibertyCity, ViceMods and GTAHub open in your browser, because their rules do not allow programs to read their lists.

## Privacy

No account and no telemetry. Mangrove contacts the five lists above, the pages that host the mods and their pictures, and its own release page on GitHub, and nothing else. Its settings, downloads and undo copies stay in the `data` folder beside the program.

## Known limits

- This is an early version, tested on one computer with Windows 11.
- Runners and their folders come from aVIary's public registry. On 24 December 2026, 25 of the 26 listed there were recognised from their folder layout. The other one has the same files as another runner, so you have to pick it yourself in Settings. Installing, switching and undoing were tested with nine of those layouts. In the game itself, Mangrove has only been used with one runner.
- A runner that is not in the registry works if it reads a `mods` folder beside its program.
- Compatibility reports know a runner by its name only. If two runners have the same name, a report can be about the other one.
- Some runners only read their mods folder. Mods that need the `plugins` or `scripts` folder, such as those for VISE, cannot be installed there.
- Saves are copied only when the runner keeps them in a `data` folder that Mangrove can find.

## Command line

    Mangrove.exe list
    Mangrove.exe check
    Mangrove.exe update
    Mangrove.exe install OWNER/NAME | ID
    Mangrove.exe on ID
    Mangrove.exe off ID
    Mangrove.exe remove ID
    Mangrove.exe undo
    Mangrove.exe find WORDS
    Mangrove.exe --runner PROGRAM list
    Mangrove.exe version

## Credits

- The mod lists belong to [aVIary](https://aviary.at/mods/), [PortWatch](https://portwatch-vi.xyz/mods/), [GTA6-Mods.io](https://gta6-mods.io) and [GTA6-Mods.fr](https://gta6-mods.fr/en/). The mods belong to their authors, and downloads come from the authors' own releases.
- The list of sources was checked against [Palm](https://github.com/signup098ezxs/Palm), another mod manager.
- Built with [egui](https://github.com/emilk/egui). The other packages are in `THIRD-PARTY.txt` in the download.

[MIT licence](LICENSE). This is an unofficial fan project. It is not connected to Rockstar Games or Take-Two Interactive and contains no game files, game code or artwork from the game. The pictures of mods in the screenshots belong to the mods' authors.
