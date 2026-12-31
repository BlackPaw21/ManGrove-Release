![Mangrove](docs/banner.png)

# Mangrove

A small mod manager for GTA VI story mode on PC, for people who already have their game running. One Windows program, no installer, about 9 MB, and free.

> **You download and install mods at your own responsibility.** Other people make them. Mangrove shows where to get them, and neither we nor Mangrove
> scanned them for viruses. Before you install one, open its page and look at how many stars it has, how good the mod looks, how old it is and who made it.
> If you are not sure, leave it out.

![My mods, drawn as a box cover](docs/page/my-mods.png)

## What it does

- **Browse about 2,000 mods from seven sites in one place:** aVIary, PortWatch, GitHub, GTA6-Mods.io, GTA6-Mods.fr, ViceMods and LibertyCity. A mod that is on several sites is shown once, as far as Mangrove can tell that it is the same one. You can switch single sites off in Settings.
- **Shows new mods soon.** Every time you open Browse, Mangrove looks for new mods in the background, at most once a minute, and at GTA6-Mods.io once an hour, as that site asks. "Refresh" asks all of them at once. What is new on the list is marked "New".
- **Finds your game setup by itself.** Mangrove needs to know the program that starts your game, and calls it the "runner". You can also pick it yourself. Mods known not to work on it are hidden, "Works on" shows only those that reviewers or players confirmed, and files go into the folders it reads.
- **Handles several setups.** Each one keeps its own mods and undo history. Change between them in Settings.
- **Takes your mods along to a new setup.** When it finds one, it checks every mod against it, shows the list with a reason for each, and asks. It copies only what you tick, with the settings you changed. Later you find this in Settings under "Copy mods".
- **Installs with one click** and first shows which files it will add, and what you should check about the mod. When you update a single mod, you first see what is new, in the author's words.
- **Picks up what your browser downloads.** Many mods can only be fetched in a browser, such as those on LibertyCity and some on GTA6-Mods.io. Press "Open its page" and download the mod there. Mangrove watches your Downloads folder for 30 minutes, finds the file and asks before it installs anything. If the page does not say what its file is called, Mangrove takes only one that is called like the mod, and the window names it, so that you can check it. Any other file you can drop on the window.
- **Reads .zip, .7z and .rar files.** The last two need Windows 11, because Mangrove opens them with a tool that Windows brings along.
- **Keeps mods up to date.** When Mangrove starts, it installs only updates that aVIary's reviewers checked. All others wait until you press "Check for updates". A mod stays with the page it came from. If only another page has a newer version, Mangrove names both and asks first. You can change that to asking first in Settings, or keep a single mod at its version.
- **Has our own trainer, [Flamingo](https://github.com/BlackPaw21/Flamingo),** in its list, with how to use it. It works in story mode only and installs like every other mod.
- **Fixes all mods with one click.** Mangrove keeps every mod in a staging folder of its own (`data\staging`) and installs from there. When an update of your setup deletes mods, press "Fix all" on My mods and they are back, with the settings they saved. On the same drive as your setup this takes almost no space, on another drive it takes as much as the mods do.
- **Undoes any change.** Every file that an install, update or removal replaced can be put back.
- **Copies your saves** before each install and update, and keeps the last ten copies.
- **Takes your game saves to another setup,** so you go on there where you stopped. The saves it replaces are copied first, and the old setup keeps its own.
- **Switches mods on and off** one by one, or all at once to play the plain game.
- **Shows all your mods** on one cover, or as a list you can filter, sort and search.
- **Resolves conflicts.** Of two mods that do not work together, the one you installed or switched on last stays on. If two mods use the same key, one gets a free key, as long as its settings file says clearly where the key is. It always tells you what it did, and you can switch this off in Settings.
- **Warns** about missing requirements before it installs anything.
- **Starts the game** with one button, through the program or launcher that you choose in Settings.
- **Dark or daylight colours.** Every button also works from the keyboard, and Ctrl with + or - changes the size of everything.
- **Updates itself** when you press "Update Mangrove". The button appears when there is a new version.

![Browse](docs/page/browse.png)

| My mods as a list | Daylight colours |
|---|---|
| ![My mods as a list](docs/page/list.png) | ![My mods in daylight colours](docs/page/daylight.png) |

## What you need

- Windows 10 or 11, 64-bit.
- Your own copy of the game, already running on your PC. Mangrove does not include, download, update or recommend any program that runs it. It only manages mods.

## Install

1. Download the zip from [Releases](../../releases/latest).
2. Unzip it into a folder of its own.
3. Start `Mangrove.exe`. It looks for the program that starts your game. If it finds none, press "Choose your runner" and pick that program.

The program is not signed, so Windows may show a warning the first time. Every release is built by GitHub, and its page shows the SHA-256.

**Update:** press "Update Mangrove" in the menu on the left, or look for a new version in Settings. Your mods, settings and undo copies stay.

**Remove:** delete its folder. Your mods stay installed.

## What happens to a download

When you install a mod, or update a single one, you see which files it adds and what was checked before anything is copied:

![The window before an install](docs/page/install.png)

1. Only HTTPS. The SHA-256 is compared whenever the author's release, aVIary or the mod's page publishes one.
2. aVIary signs its list of reviewed mods. Mangrove checks that signature and does not use a list that somebody else changed.
3. Archives that try to write outside their folder are refused.
4. **No virus scan by Mangrove, unless you switch it on.** With the switch in Settings, Microsoft Defender scans the archive and its contents, and without a clean result nothing is installed. The window that opens before an install says when a mod was not scanned. It also has a link that looks the file up on VirusTotal in your browser, by its checksum, without uploading anything.
5. Some files come from the server of the site that lists the mod. Then the window shows what that site says about its own virus scan. A file that the site did not scan is not fetched, its page opens instead.

None of this proves that a mod is safe. Prefer mods marked "Reviewed", which aVIary's reviewers checked, and look at the stars and the page of every other one.

Mangrove treats its own updates the same way. It also starts the new version once as a test before it replaces the old one, and refuses a release without a checksum.

VISE is installed by its own installer. While Flamingo is installed, Mangrove keeps VISE's own menu switched off, because Flamingo takes its place. It comes back when you remove Flamingo. Some mods build their files with an installer that needs you. For those, Mangrove only tells you about new versions.

## What it does not do

Mangrove follows [Rockstar's mod guidelines](https://www.rockstargames.com/community-resources/mod-guidelines) as well as it can:

- It is for story mode. Multiplayer mods are not listed and cannot be installed.
- Mods that unlock what has to be paid for (GTA+, the Ultimate Edition, the Vintage Vice City pack) are not listed and cannot be installed.
- 18+ mods are not listed and cannot be installed.
- Programs that start or run the game are not listed.
- Mods that aVIary's reviewers turned down, for example because of malware, are not listed.
- It costs nothing, and it shows no advertising.

It goes by the names, texts and categories on the seven sites, so a wrong label can slip through. Please [report it](../../issues).

LibertyCity gives its files only to browsers, so Mangrove opens the mod's page there and does not try to get around that.

## Privacy

No account and no telemetry. Mangrove contacts the seven sites above, the pages that host the mods and their pictures, and its own release page on GitHub, and nothing else. A site that you switch off in Settings is no longer asked for its list. While Mangrove waits for a download from your browser, it looks at the names of the files in your Downloads folder, and reads those that are new there. The search for the program that starts your game reads only folder and file names on your drives and the first two bytes of the programs it finds. The result stays on this PC. Its settings, downloads and undo copies stay in the `data` folder beside the program.

## Known limits

- This is an early version, tested on one computer with Windows 11.
- The known game setups and their folders come from aVIary's public registry. Installing, switching and undoing were tested with nine folder layouts. In the game itself, Mangrove has only been used with one.
- A setup that is not in the registry works if it reads a `mods` folder beside its program.
- Compatibility reports know a setup by its name only. If two have the same name, a report can be about the other one.
- The search looks four folders deep on each drive, and only finds what aVIary's registry lists. Add others with "Add a runner".
- Whether a mod works on another setup comes from the reports of aVIary and PortWatch and from what the two have in common. Most mods have no report, and the list says so.
- A mod with an installer of its own cannot be copied to another setup.
- Some setups only read their mods folder. Mods that need the `plugins` or `scripts` folder, such as those for VISE, cannot be installed there.
- Saves are copied only when they lie in a `data` folder that Mangrove can find. A new setup has to start the game once before it can take saves from another one.

## Command line

    Mangrove.exe list
    Mangrove.exe check
    Mangrove.exe update
    Mangrove.exe repair
    Mangrove.exe install OWNER/NAME | ID
    Mangrove.exe on ID
    Mangrove.exe off ID
    Mangrove.exe remove ID
    Mangrove.exe undo
    Mangrove.exe find WORDS
    Mangrove.exe runners
    Mangrove.exe --runner PROGRAM list
    Mangrove.exe version

## Source code

The whole program is on this page, under the MIT licence. To build it yourself you need [Rust](https://rustup.rs) and the Visual C++ build tools. Version 1.100.1 is the one GitHub builds with; with 1.101 one test fails.

    rustup toolchain install 1.100.1
    cargo +1.100.1 test --locked
    cargo +1.100.1 build --release --locked

The program is then `target\release\mangrove.exe`. Each release brings its code here in one commit. The work in between, and GitHub's build of the downloads, happen in a private repository.

## Credits

- The mod lists belong to [aVIary](https://aviary.at/mods/), [PortWatch](https://portwatch-vi.xyz/mods/), [GTA6-Mods.io](https://gta6-mods.io), [GTA6-Mods.fr](https://gta6-mods.fr/en/), [ViceMods](https://vicemods.net/mods) and [LibertyCity](https://libertycity.net/files/gta-6/mods/). The mods belong to their authors. Downloads come from the authors' own releases, or from the site that hosts the file.
- Thanks to **celguar**, who shared [his own version of Mangrove](https://git.gtahub.st/celg/Mangrove-Manager) and helped us improve this one. LibertyCity, ViceMods, installing mods from GTA HUB and from ViceMods' own server, what a mod needs, and the "Mods folder" button came from there.
- The list of sources was checked against [Palm](https://github.com/signup098ezxs/Palm), another mod manager.
- Built with [egui](https://github.com/emilk/egui). The other packages are in `THIRD-PARTY.txt` in the download.

[MIT licence](LICENSE). This is an unofficial fan project. It is not made, endorsed or supported by Rockstar Games or Take-Two Interactive, and it contains no game files, game code or artwork from the game. The pictures of mods in the screenshots belong to the mods' authors.
